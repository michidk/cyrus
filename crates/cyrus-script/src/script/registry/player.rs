//! Explicit grounded player updates retain movement continuation with the logical actor.
use super::ScriptWorld;
use crate::player::{
    data::PlayerScene,
    grounded::{self, ForwardWalk, GroundedUpdate, GroundedWalk, LiveBounds, StaticGroundQuery},
    placement::PlayerPose,
    runtime::GroundedTick,
    turn,
    walk::WalkingStartup,
};
use crate::script::CombatFlags;
use crate::script::JumpMotion;
use crate::script::LivingState;
use crate::script::MotionDirection;
use crate::script::ScriptControl;
use crate::script::locomotion::StepDirection;
use crate::script::registry::ActionWords;
use anyhow::{Context, Result, ensure};
use cyrus_assets::animation::{Animations, ModelFrame};
use cyrus_assets::surface::Surface;
use cyrus_collision::ground::SupportHistory;
use cyrus_soup::{AnimationGroup, Attribute, Native};
use cyrus_world::animation::AnimationSound;

#[derive(Clone)]
pub(super) struct PlayerMovement {
    startup: WalkingStartup,
    pub(super) history: SupportHistory,
    veto: i32,
    accepted_forward: Option<bool>,
    pub(super) latches: super::attack_input::AttackLatches,
}

pub(crate) struct GroundedPresentation {
    pub pose: PlayerPose,
    pub frame: Option<ModelFrame>,
    pub surface: cyrus_assets::surface::Surface,
}

/// Held Faithful keyboard sample and the independently retained walk-mode toggle.
#[derive(Clone, Copy, Debug)]
pub struct PlayerControllerInput<'a> {
    pub held: &'a crate::player::input::PlayerInput,
    pub walk_mode: bool,
    /// The retained automatic-defence toggle.
    pub auto_defend: bool,
    /// A steering mod: the heading the held direction steers toward, in place of the held
    /// left and right turn. Faithful samples carry `None`.
    pub steer: Option<u16>,
    /// A mod's ownership of ground locomotion this update; `None` leaves it to the original.
    pub claim: Option<crate::player::input::LocomotionClaim>,
    /// Collision probes a mod asked for; answered while a claim is active.
    pub probes: Option<&'a crate::player::input::CollisionProbes>,
}

/// The selected player's state, for mods that own its locomotion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocomotionStatus {
    /// Position in Q8 map units (eight fractional bits), original axes.
    pub position: [i32; 3],
    /// Heading in 1/2048 turns.
    pub heading: u16,
    /// A jump or fall is in progress.
    pub airborne: bool,
    /// `attr_forward_walk` and `attr_forward_speed`: map units per nominal update.
    pub walk_speed: u8,
    pub run_speed: u8,
    /// A weapon is drawn or the combat stance is on, so claimed walking and running use the
    /// fight groups and these fight speeds (`attr_fight_forward_walk`, `attr_fight_forward_speed`).
    pub armed: bool,
    pub fight_walk_speed: u8,
    pub fight_run_speed: u8,
    /// The playing animation group, the one waiting to follow it, and the group the player
    /// returns to when nothing is requested.
    pub animation: Option<AnimationGroup>,
    pub pending_animation: Option<AnimationGroup>,
    pub idle_animation: Option<AnimationGroup>,
}

impl ScriptWorld {
    /// The selected player's state, or `None` before one exists.
    pub fn locomotion_status(&self) -> Option<LocomotionStatus> {
        let id = self.selected_player()?;
        let actor = &self.actors[id.index];
        let control = actor.control.as_ref()?;
        let local = &self.spatial(id).ok()?.local;
        let playback = actor
            .animation
            .as_ref()
            .map(|animation| &animation.playback);
        Some(LocomotionStatus {
            position: local.position,
            heading: local.wrapped_angles()[1],
            airborne: control.queued_motion != JumpMotion::NONE
                || control.falling_state != JumpMotion::NONE,
            walk_speed: actor.attributes[Attribute::ForwardWalk],
            run_speed: actor.attributes[Attribute::ForwardSpeed],
            armed: control.weapon_drawn
                || control
                    .combat
                    .as_ref()
                    .is_some_and(|combat| combat.flags.contains(CombatFlags::STANCE)),
            fight_walk_speed: actor.attributes[Attribute::FightForwardWalk],
            fight_run_speed: actor.attributes[Attribute::FightForwardSpeed],
            animation: playback.and_then(|playback| playback.current_group()),
            pending_animation: playback.and_then(|playback| playback.pending_group()),
            idle_animation: playback.map(|playback| playback.default_group()),
        })
    }
}

impl ScriptWorld {
    /// Run supported death or sheathed grounded control at the ordinary native hook.
    /// Animation/queued stages precede this; continuation and late response follow it.
    pub fn advance_player_controller(
        &mut self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        timing: crate::clock::ClockStep,
        inputs: super::ScriptInputs<'_>,
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<bool> {
        use crate::player::controller::{
            SheathedAction, SheathedControllerState, select_sheathed_action,
        };
        self.run_player_native_hook(id, &mut |world| {
            let actor = &world.actors[id.index];
            let control = actor
                .control
                .as_ref()
                .context("player controller control unavailable")?;
            let sliding = control.slide_flag;
            world.globals.begin_player_controller(
                timing.nominal_ticks,
                control.queued_motion,
                control.falling_state,
            )?;
            if sliding == 0 && world.globals.player_pending_action() {
                world.run_pending_player_action(id, inputs, random, sounds)?;
            }
            if world
                .globals
                .finish_player_controller(timing.nominal_ticks)?
            {
                return world.advance_selected_death_controller(
                    id,
                    inputs,
                    timing.nominal_ticks,
                    random,
                    sounds,
                );
            }
            let input = inputs
                .player
                .player_controller
                .context("player controller input unavailable")?;
            if let (Some(tap_time), Some(scale)) =
                (query.scene.settings.tap_time, inputs.clock.frame_scale)
            {
                world.update_attack_latches(
                    id,
                    input.held,
                    tap_time,
                    scale as i32,
                    timing.nominal_ticks as i32,
                );
            }
            let actor = &world.actors[id.index];
            let control = actor.control.as_ref().expect("validated control");
            let group = actor
                .animation
                .as_ref()
                .context("player controller animation unavailable")?
                .playback
                .current_group();
            let idle = world.globals.prepare_player_idle(
                control.rope_attached,
                group,
                actor.attributes[Attribute::Weight],
                random,
            )?;
            if let Some(group) = idle {
                let position = world.spatial(id)?.local.position;
                let surface = world.actor_surface(id)?;
                let event_context = super::effects::ActorEventContext::capture(world, id);
                let event_camera = &mut world.camera.state;
                let event_effects = &mut world.effects;
                let animation = world.actors[id.index]
                    .animation
                    .as_mut()
                    .expect("validated animation");
                let frame = animation.playback.request_with_sounds(
                    group,
                    0,
                    timing.nominal_ticks,
                    &mut |sound| {
                        if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                            return event_context.dispatch(
                                flags,
                                event_camera.as_mut(),
                                event_effects,
                            );
                        }
                        sounds(
                            id,
                            super::super::ScriptSound::Animation {
                                sound,
                                surface: Some(surface),
                                position: Some(position),
                            },
                        )
                    },
                )?;
                animation.frame = frame.or(animation.frame);
            }
            {
                // Queued motion 3 ends once the actor is back on its default group.
                let actor = &mut world.actors[id.index];
                let at_default = actor.animation.as_ref().is_some_and(|animation| {
                    animation.playback.current_group() == Some(animation.playback.default_group())
                });
                if let Some(control) = actor.control.as_mut()
                    && control.queued_motion == JumpMotion::BACKWARD
                    && at_default
                {
                    control.queued_motion = JumpMotion::NONE;
                }
            }
            let lockout = world
                .globals
                .lockout()
                .context("player controller lockout unavailable")?;
            if lockout != 0 {
                return Ok(());
            }
            let dialogue_state = world
                .globals
                .dialogue_state()
                .context("player controller dialogue mode unavailable")?;
            let menu_state = world.globals.menu_state();
            if dialogue_state == 1 || menu_state == 1 {
                return Ok(());
            }
            let control = world.actors[id.index]
                .control
                .as_ref()
                .expect("validated control");
            ensure!(
                !control.rope_attached
                    && (matches!(
                        control.living_state,
                        LivingState::ORDINARY
                            | LivingState::DRAWING_SWORD
                            | LivingState::SHEATHING_SWORD
                            | LivingState::LIGHTING_TORCH
                            | LivingState::DOUSING_TORCH
                    ) || control.living_state.is_ledge()),
                "player controller requires a grounded or airborne state without rope"
            );
            // Under the slope response's slide the movement and jump helpers all refuse
            // (preservation player.md, controller under sliding motion).
            let sliding = control.slide_flag != 0;

            let airborne = control.queued_motion != JumpMotion::NONE
                || control.falling_state != JumpMotion::NONE;
            // Holding a weapon or the combat flag selects the armed movement dispatch.
            let holding = {
                let actor = &world.actors[id.index];
                let (holding, _, _) = super::super::activation::weapon_predicates(
                    control.living_state,
                    Some(super::super::ActivationAnimation { group }),
                    control.combat_death_default.is_some(),
                    control.weapon_drawn,
                    actor.attributes[Attribute::HoldingWeapon],
                    inputs
                        .hud
                        .map(|hud| hud.inventory_ready())
                        .transpose()?
                        .unwrap_or(false),
                    inputs.shell_execution.unwrap_or(false),
                );
                holding
            };
            let armed = holding
                || control
                    .combat
                    .as_ref()
                    .is_some_and(|combat| combat.flags.contains(CombatFlags::STANCE));
            let action = select_sheathed_action(
                input.held,
                SheathedControllerState {
                    lockout,
                    dialogue_state,
                    menu_state,
                    walk_mode: input.walk_mode,
                    armed,
                },
            )?;
            if matches!(action, SheathedAction::Returned(_)) {
                // The view key leaves the movement dispatch only; the armed look-key handling runs.
                if holding
                    && matches!(
                        action,
                        SheathedAction::Returned(crate::player::controller::ControllerReturn::View)
                    )
                {
                    world
                        .run_armed_combat_keys(id, input, query, inputs, timing, random, sounds)?;
                }
                return Ok(());
            }
            if world.actors[id.index]
                .control
                .as_ref()
                .expect("validated control")
                .living_state
                == LivingState::HANGING
            {
                return world.control_ledge_player(id, query, inputs, timing, sounds, random);
            }
            // The drawing group and the scabbard-grip idle group return before turning.
            let group = world.actors[id.index]
                .animation
                .as_ref()
                .and_then(|animation| animation.playback.current_group());
            if matches!(
                group,
                Some(AnimationGroup::SHEATH_SWORD | AnimationGroup::DRAW_SWORD)
            ) {
                return Ok(());
            }
            if let (Some(_), Some(probes)) = (input.claim, input.probes) {
                probes.answer(|probe| world.probe_player_segment(id, query, probe))?;
            }
            if let Some(claim) = input.claim {
                // A mod owns ground locomotion: nothing of the original turn, walk, run or
                // sidestep selection runs. Airborne and sliding stay with the engine.
                if airborne {
                    // Air control: a jump's forward displacement follows the actor's heading, so
                    // the claimed heading steers it. A mod keeps the jump straight by claiming
                    // the heading the player already has.
                    world.face_claimed_heading(id, claim)?;
                    world.update_claimed_bank(id, 0, false)?;
                }
                if !airborne && !sliding {
                    world.run_claimed_locomotion(id, claim, armed, timing, sounds)?;
                    if claim.jump {
                        let jump = crate::player::input::PlayerInput {
                            jump: true,
                            ..Default::default()
                        };
                        world.jump_key_arbitration(id, &jump, query, inputs, timing, sounds)?;
                    }
                }
                if holding {
                    world
                        .run_armed_combat_keys(id, input, query, inputs, timing, random, sounds)?;
                }
                return Ok(());
            }
            world.turn_player(id, input.held, holding, timing, sounds)?;
            if airborne {
                world.control_airborne_player(id, input.held)?;
                if holding {
                    world
                        .run_armed_combat_keys(id, input, query, inputs, timing, random, sounds)?;
                }
                return Ok(());
            }
            let moved = match action {
                SheathedAction::Returned(_) | SheathedAction::Idle => Ok(()),
                _ if sliding => Ok(()),
                _ if jump_replaces_movement(input.held, holding, group) => {
                    world.start_player_key_jump(id, query, inputs, timing, sounds)?;
                    Ok(())
                }
                SheathedAction::Sidestep(strafe) => {
                    let function = match strafe {
                        super::super::locomotion::Strafe::Left => Native::MoveLeft,
                        super::super::locomotion::Strafe::Right => Native::MoveRight,
                    };
                    world.step_player(id, function, inputs, sounds, Some(&mut *random))
                }
                // Deep water delegates WalkForward to MoveForward and an armed stance walks in
                // `anim_fight_run` (preservation SOUP.md); only the unarmed dry walk is the walking stage.
                SheathedAction::WalkForward
                    if walk_forward_is_scripted(armed, world.actor_surface(id)?) =>
                {
                    world.step_player(id, Native::WalkForward, inputs, sounds, Some(&mut *random))
                }
                SheathedAction::WalkForward => {
                    world.advance_player_walking(id, query, timing, false, sounds)?;
                    world.flush_surface_transitions(id, timing.nominal_ticks, random, sounds)?;
                    Ok(())
                }
                SheathedAction::RunForward => {
                    world.step_player(id, Native::MoveForward, inputs, sounds, Some(&mut *random))
                }
                SheathedAction::RunBackward => {
                    world.step_player(id, Native::MoveBackward, inputs, sounds, Some(&mut *random))
                }
                SheathedAction::WalkBackward => {
                    world.step_player(id, Native::WalkBackward, inputs, sounds, Some(&mut *random))
                }
            };
            moved?;
            if !sliding {
                world.jump_key_arbitration(id, input.held, query, inputs, timing, sounds)?;
            }
            if holding {
                world.run_armed_combat_keys(id, input, query, inputs, timing, random, sounds)?;
            }
            Ok(())
        })
    }

    /// Sample the armed controller's opponent proximity before keyed combat dispatch.
    /// The chance probe temporarily targets the player itself, chooses the nearest
    /// eligible attacker, evaluates horizontal distance, then clears the target.
    /// Its distance result does not select an action or change animation.
    fn sample_player_combat_proximity(
        &mut self,
        id: super::ScriptActorId,
        random: &mut cyrus_game::random::EngineRandom,
    ) -> Result<()> {
        if random.draw().wrapping_mul(100) / 32767 >= 2 {
            return Ok(());
        }
        self.actors[id.index]
            .control
            .as_mut()
            .and_then(|control| control.combat.as_mut())
            .context("player proximity combat record unavailable")?
            .target = Some(id);
        let result = (|| -> Result<()> {
            let origin = self.query_position(id)?;
            let mut nearest = None;
            let mut bound = 65535;
            for candidate in self.player_attackers(id)? {
                let position = self.query_position(candidate)?;
                let delta = std::array::from_fn(|axis| position[axis].wrapping_sub(origin[axis]));
                let distance = cyrus_collision::distance::rounded_distance(delta)?;
                if distance < bound {
                    bound = distance;
                    nearest = Some(delta);
                }
            }
            if let Some([x, _, z]) = nearest {
                // The original evaluates this distance but does not act on its result.
                let _ = cyrus_collision::distance::rounded_distance([x, 0, z])?;
            }
            Ok(())
        })();
        self.actors[id.index]
            .control
            .as_mut()
            .and_then(|control| control.combat.as_mut())
            .expect("validated player proximity combat record")
            .target = None;
        result
    }

    /// The armed look-key handling and attack keys, which run while the jump key is up.
    #[allow(clippy::too_many_arguments)] // The controller's per-iteration services.
    fn run_armed_combat_keys(
        &mut self,
        id: super::ScriptActorId,
        input: PlayerControllerInput<'_>,
        query: super::ground::OrdinaryGroundQuery<'_>,
        inputs: super::ScriptInputs<'_>,
        timing: crate::clock::ClockStep,
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        self.sample_player_combat_proximity(id, random)?;
        if input.held.jump || self.globals.activation_consumes_action(input.held.action) {
            return Ok(());
        }
        let settings = &query.scene.settings;
        ensure!(
            settings.tap_time.is_some(),
            "player attack tap_time absent; re-export world"
        );
        let stance = super::attack_input::StanceSettings {
            sheath_delay: settings
                .sheath_sword_delay
                .context("player sheath_sword_delay absent; re-export world")?,
            defend_interval: settings
                .defend_interval
                .context("player cyrus_defend_interval absent; re-export world")?,
            auto_defend: input.auto_defend,
            nominal_ticks: timing.nominal_ticks as i32,
        };
        if !self.control_player_stance(id, input.held, stance, inputs, random, sounds)? {
            self.control_player_attack(id, input.held, inputs, random, sounds)?;
        }
        Ok(())
    }

    /// The grounded jump key, after movement dispatch. Running or walking jump groups with the
    /// step held set both directional-state bytes and wait for the jump window; any other state
    /// starts the selected jump entry.
    fn jump_key_arbitration(
        &mut self,
        id: super::ScriptActorId,
        held: &crate::player::input::PlayerInput,
        query: super::ground::OrdinaryGroundQuery<'_>,
        inputs: super::ScriptInputs<'_>,
        timing: crate::clock::ClockStep,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        if !held.jump {
            return Ok(());
        }
        let actor = &mut self.actors[id.index];
        let animation = actor
            .animation
            .as_ref()
            .context("jump arbitration animation unavailable")?;
        let (group, exit_reached) = (
            animation.playback.current_group(),
            animation.playback.exit_reached(),
        );
        let step_type = actor.attributes[Attribute::StepType];
        let control = actor
            .control
            .as_mut()
            .context("jump arbitration control unavailable")?;
        if control
            .actions
            .iter()
            .any(|byte| byte & ActionWords::JUMP_RIGHT != 0)
        {
            return Ok(());
        }
        if group.is_some_and(|group| {
            (AnimationGroup::FIRST_LAND_GROUP..=AnimationGroup::LAST_LAND_GROUP).contains(&group)
        }) || control.queued_motion != JumpMotion::NONE
            || control.falling_state != JumpMotion::NONE
        {
            control.actions.iter_mut().for_each(|byte| *byte &= !3);
            return Ok(());
        }
        let step_hold = step_type == 0 || StepDirection::Forward.counter(control.move_counter) == 3;
        if step_hold
            && matches!(group, Some(AnimationGroup::RUN | AnimationGroup::RUN_TORCH))
            && !exit_reached
        {
            control.actions.pending |= ActionWords::JUMPS;
            control.jump_window = 0;
            return Ok(());
        }
        self.start_player_key_jump(id, query, inputs, timing, sounds)
    }

    /// Jump-key arbitration uses the zero-argument Jump rows, including the armed standing jump.
    /// The parameterized ordinary jump entry remains owned by the deferred jump window.
    /// See preservation's player.md#jump-key-arbitration and #script-jump.
    fn start_player_key_jump(
        &mut self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        inputs: super::ScriptInputs<'_>,
        timing: crate::clock::ClockStep,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let group = self.actors[id.index]
            .animation
            .as_ref()
            .context("player jump entry animation unavailable")?
            .playback
            .current_group();
        if jump_key_refused(self.actor_surface(id)?, group) {
            return Ok(());
        }
        let environment = super::transition::ObstacleEnvironment {
            selected_player: Some(id),
            auto_grab: false,
            item_system_ready: inputs
                .hud
                .map(super::super::ScriptHud::inventory_ready)
                .transpose()?
                .unwrap_or(false),
            shell_execution: inputs.shell_execution.unwrap_or(false),
            ticks: timing.nominal_ticks,
        };
        let ledge_timing = super::ledge_states::LedgeTiming {
            fine_ticks: inputs
                .clock
                .fine_ticks
                .context("jump arbitration needs the step's fine-tick increment")?,
            frame_scale: Some(timing.frame_scale),
        };
        self.begin_script_jump(
            id,
            Some(super::LocomotionGeometry {
                ground: query,
                environment,
            }),
            environment,
            ledge_timing,
            sounds,
        )
    }

    /// The controller in the ledge states. The jump key drops a hanging player through the hang
    /// release (refused during the jump cooldown and the action inhibition). Plain left/right
    /// shimmies without forward/backward input; forward requests a climb and backward releases.
    /// Directional requests follow jump handling, per preservation's player controller rules.
    fn control_ledge_player(
        &mut self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        inputs: super::ScriptInputs<'_>,
        timing: crate::clock::ClockStep,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
        random: &mut cyrus_game::random::EngineRandom,
    ) -> Result<()> {
        let held = inputs
            .player
            .player_controller
            .context("ledge controller input unavailable")?
            .held;
        if !self.actors[id.index]
            .control
            .as_ref()
            .is_some_and(|control| control.living_state == LivingState::HANGING)
        {
            return Ok(());
        }
        if !held.forward && !held.backward {
            let function = if held.left {
                Some(Native::MoveLeft)
            } else if held.right {
                Some(Native::MoveRight)
            } else {
                None
            };
            if let Some(function) = function {
                self.step_player(id, function, inputs, sounds, Some(random))?;
            }
        }
        let environment = super::transition::ObstacleEnvironment {
            selected_player: Some(id),
            auto_grab: false,
            item_system_ready: inputs
                .hud
                .map(super::super::ScriptHud::inventory_ready)
                .transpose()?
                .unwrap_or(false),
            shell_execution: inputs.shell_execution.unwrap_or(false),
            ticks: timing.nominal_ticks,
        };
        let fine_ticks = inputs
            .clock
            .fine_ticks
            .context("ledge controller needs the step's fine-tick increment")?;
        let timing = super::ledge_states::LedgeTiming {
            fine_ticks,
            frame_scale: Some(timing.frame_scale),
        };
        let control = self.actors[id.index]
            .control
            .as_ref()
            .context("ledge controller control unavailable")?;
        if held.jump
            && control.living_state == LivingState::HANGING
            && control.queued_motion == JumpMotion::NONE
            && control.falling_state == JumpMotion::NONE
            && self.globals.conditional_ticks()? == 0
        {
            self.ledge_hang_release(id, query, environment, timing, sounds)?;
        }
        if held.forward
            && self.actors[id.index]
                .control
                .as_ref()
                .is_some_and(|control| control.living_state == LivingState::HANGING)
        {
            self.ledge_climb_request(id, query, environment, timing, sounds)?;
        }
        if held.backward
            && self.actors[id.index]
                .control
                .as_ref()
                .is_some_and(|control| control.living_state == LivingState::HANGING)
        {
            self.ledge_hang_release(id, query, environment, timing, sounds)?;
        }
        Ok(())
    }

    /// The pending action (raised by a steep fatal landing): death animation override 74 and
    /// death-owning health -255 sourced from the player itself. The flag stays raised.
    fn run_pending_player_action(
        &mut self,
        id: super::ScriptActorId,
        inputs: super::ScriptInputs<'_>,
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        self.globals
            .set_player_death_override_group(i32::from(AnimationGroup::LAND_DEATH))?;
        let source = super::super::activation::NativeSource::Actor {
            generation: id.generation,
            index: id.index,
        };
        self.apply_selected_death_health(id, -255, Some(source), inputs, Some(random), sounds)
    }

    /// The sheathed player's controller while its queued or falling byte is nonzero. Turning
    /// has been skipped and every movement helper refuses, so only these writes remain: forward
    /// steering of queued motion 1 in `anim_jump_start` and `anim_jump_start_torch`, the falling jump key's clearing of the
    /// companion motion byte, and the jump-key arbitration that clears the directional-state
    /// low bits.
    fn control_airborne_player(
        &mut self,
        id: super::ScriptActorId,
        held: &crate::player::input::PlayerInput,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let group = self.actors[index]
            .animation
            .as_ref()
            .and_then(|animation| animation.playback.current_group());
        let rope_jump_latched = self.player_state.rope.latch;
        let control = self.actors[index]
            .control
            .as_mut()
            .context("airborne player control unavailable")?;
        steer_airborne(control, group, held, rope_jump_latched);
        Ok(())
    }

    /// One of the controller's steppers (`MoveForward` for running, `MoveLeft` or `MoveRight` for a
    /// sidestep): the scripted native with duration 1, run synchronously on the selected player.
    /// The ordinary late stages resolve its translation.
    pub fn step_player(
        &mut self,
        id: super::ScriptActorId,
        function: Native,
        inputs: super::ScriptInputs<'_>,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
        random: Option<&mut cyrus_game::random::EngineRandom>,
    ) -> Result<()> {
        let operation = super::super::tasks::LocomotionOperation::named(function)
            .with_context(|| format!("player step: {function} is not a movement native"))?;
        self.step_player_operation(id, operation, inputs, sounds, random)
    }

    /// [`Self::step_player`] for a movement operation, including the attack lunge.
    pub(super) fn step_player_operation(
        &mut self,
        id: super::ScriptActorId,
        operation: super::super::tasks::LocomotionOperation,
        inputs: super::ScriptInputs<'_>,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
        random: Option<&mut cyrus_game::random::EngineRandom>,
    ) -> Result<()> {
        let function = operation.native();
        let index = self.resolve(id)?;
        let ordinary_actors = self
            .actor_lists
            .as_ref()
            .and_then(|lists| lists.retained_selected())
            .map(<[_]>::to_vec);
        let mut host = super::GameHost {
            native_source_program: None,
            world: self.world,
            animation_system: self.updates.animation_system,
            task_system: self.updates.task_system,
            index,
            generation: self.generation,
            ordinary_actors: ordinary_actors.as_deref(),
            walk_map_count: self.walk_nodes.as_ref().map(|nodes| nodes.map_count()),
            registry: self,
            sounds: Some(sounds),
            random,
            inputs,
        };
        host.native_task_call(
            (
                function,
                super::super::tasks::NativeTaskMode::SynchronousMovement(operation),
            ),
            &[cyrus_soup::Argument::Integer(1)],
            cyrus_soup::Invocation {
                elapsed: Some(0),
                unpaused_tasks: 0,
                unpaused_blocking_tasks: 0,
            },
        )
        .with_context(|| format!("player {function} step"))?;
        Ok(())
    }

    /// Whether the turn accumulators of the selected player add the fight-turn attributes
    /// (`attr_fight_turn_accel` up to `attr_fight_turn_speed`) instead of SYSTEM.INI's
    /// `turn_speed` up to `turn_max_speed`: the player holds a weapon and plays a group other
    /// than 18 or 31, or its hand item is 51.
    pub(super) fn player_turn_uses_fight_values(
        &self,
        id: super::ScriptActorId,
        inputs: super::ScriptInputs<'_>,
    ) -> Result<bool> {
        let actor = &self.actors[id.index];
        let Some(control) = actor.control.as_ref() else {
            return Ok(false);
        };
        let group = actor
            .animation
            .as_ref()
            .and_then(|animation| animation.playback.current_group());
        let (holding, _, _) = super::super::activation::weapon_predicates(
            control.living_state,
            actor
                .animation
                .as_ref()
                .map(|_| super::super::ActivationAnimation { group }),
            control.combat_death_default.is_some(),
            control.weapon_drawn,
            actor.attributes[Attribute::HoldingWeapon],
            inputs
                .hud
                .map(|hud| hud.inventory_ready())
                .transpose()?
                .unwrap_or(false),
            inputs.shell_execution.unwrap_or(false),
        );
        Ok(turn::fight_values_selected(
            holding,
            group,
            control.held_item,
        ))
    }

    /// Ordinary keyboard ground turn of the selected player, with its
    /// turn animation (not requested while a weapon is held or in deep water) and roll, following preservation's
    /// [ground-turn rules](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/player.md#ground-turn-eligibility-and-animation).
    /// The installed `mouse_turn` is 0; a SYSTEM.INI edited to enable mouse
    /// turning is not detected (the setting is not exported) and is ignored.
    fn turn_player(
        &mut self,
        id: super::ScriptActorId,
        held: &crate::player::input::PlayerInput,
        holding_weapon: bool,
        timing: crate::clock::ClockStep,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let animation_barred = holding_weapon || self.actor_surface(id)?.is_deep_water();
        let control = self.actors[index]
            .control
            .as_ref()
            .context("player turn control unavailable")?;
        let torch = control.torch_burning != 0;
        // Actor bytes +0x1b2 and +0x1b3: the falling and queued-motion bytes.
        let eligible = control.falling_state == JumpMotion::NONE
            && control.queued_motion == JumpMotion::NONE
            && if held.walk {
                !control.living_state.is_ledge()
            } else {
                matches!(
                    control.living_state,
                    LivingState::ORDINARY | LivingState::LANDED_ON_ACTOR
                )
            };
        let running = matches!(
            self.actors[index]
                .animation
                .as_ref()
                .and_then(|animation| animation.playback.current_group()),
            Some(AnimationGroup::RUN | AnimationGroup::RUN_TORCH)
        );
        let angles = self.spatial(id)?.local.angles;
        let result = turn::ground_turn(
            (angles[1] & 2047) as u16,
            (angles[2] & 2047) as u16,
            turn::GroundTurnInput {
                delta: self.globals.turn.delta(timing.frame_scale),
                running,
                torch,
                walk_key: held.walk,
                forward_or_backward: held.forward || held.backward,
                eligible,
                animation_barred,
            },
        );
        let (heading, roll) = (result.heading, result.roll);
        if let Some(group) = result.group {
            let position = self.spatial(id)?.local.position;
            let surface = self.actor_surface(id)?;
            let event_context = super::effects::ActorEventContext::capture(self, id);
            let event_camera = &mut self.camera.state;
            let event_effects = &mut self.effects;
            let animation = self.actors[index]
                .animation
                .as_mut()
                .context("player turn animation unavailable")?;
            let frame = animation.playback.request_with_sounds(
                group,
                0,
                timing.nominal_ticks,
                &mut |sound| {
                    if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                        return event_context.dispatch(flags, event_camera.as_mut(), event_effects);
                    }
                    sounds(
                        id,
                        super::super::ScriptSound::Animation {
                            sound,
                            surface: Some(surface),
                            position: Some(position),
                        },
                    )
                },
            )?;
            animation.frame = frame.or(animation.frame);
        }
        let spatial = self
            .spatial
            .as_mut()
            .context("player spatial registry unavailable")?
            .actor_mut(index)?;
        if spatial.local.angles[1] != i32::from(heading)
            || spatial.local.angles[2] != i32::from(roll)
        {
            spatial.local.angles[1] = i32::from(heading);
            spatial.local.angles[2] = i32::from(roll);
            spatial.refresh_player_transform()?;
        }
        Ok(())
    }

    /// The first contact of a segment with the static faces the engine gathered near the player
    /// or with the terrain surface, nearest the start. Points and the segment are in map units.
    /// Geometry outside the gathered neighbourhood is not seen.
    pub fn probe_player_segment(
        &self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        probe: crate::player::input::Probe,
    ) -> Result<Option<crate::player::input::ProbeHit>> {
        use crate::player::input::ProbeHit;
        self.require_collision_query(id, query.prepared, query.scene, query.animations)?;
        ensure!(
            probe.start.iter().chain(&probe.end).all(|v| v.is_finite()),
            "collision probe: non-finite segment"
        );
        let round = |p: [f32; 3]| p.map(|v| v.round().clamp(-1.0e9, 1.0e9) as i32);
        let (start, end) = (round(probe.start), round(probe.end));
        let distance = |p: [f32; 3]| {
            (0..3)
                .map(|axis| f64::from(p[axis] - start[axis] as f32).powi(2))
                .sum::<f64>()
        };
        let poses = self.ordinary_collision_poses(query.prepared)?;
        let models = query
            .scene
            .actor_collision
            .as_ref()
            .context("collision probe live geometry unavailable")?;
        let mut best: Option<(f64, ProbeHit)> = None;
        for (_, contact) in query.scene.static_collision.runtime_segment_contacts(
            &query.prepared.candidates,
            models,
            &poses,
            start,
            end,
            query.sidedness,
            None,
        )? {
            let contact = contact.integer()?;
            let point = contact.point.map(|v| v as f32);
            let length = contact
                .normal
                .iter()
                .map(|&v| f64::from(v).powi(2))
                .sum::<f64>()
                .sqrt()
                .max(1.0);
            let hit = ProbeHit {
                point,
                normal: contact.normal.map(|v| (f64::from(v) / length) as f32),
            };
            if best.is_none_or(|(nearest, _)| distance(point) < nearest) {
                best = Some((distance(point), hit));
            }
        }
        if let Some(hit) = query
            .scene
            .terrain
            .as_ref()
            .and_then(|terrain| terrain_crossing(terrain, probe))
            && best.is_none_or(|(nearest, _)| distance(hit.point) < nearest)
        {
            best = Some((distance(hit.point), hit));
        }
        Ok(best.map(|(_, hit)| hit))
    }

    /// Face the heading a mod claimed.
    fn face_claimed_heading(
        &mut self,
        id: super::ScriptActorId,
        claim: crate::player::input::LocomotionClaim,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let spatial = self
            .spatial
            .as_mut()
            .context("claimed heading spatial registry unavailable")?
            .actor_mut(index)?;
        spatial.local.angles[1] = i32::from(claim.heading & 2047);
        Self::rebuild_claimed_orientation(spatial)
    }

    // A claim supplies absolute facing. Incrementally composing yaw and bank deltas in the
    // original rotation mode accumulates tilt: Euler rotations do not commute. Rebuild only
    // the claimed pose, preserving the ordinary angle snapshot used by axis locks.
    fn rebuild_claimed_orientation(
        spatial: &mut super::super::spatial::ActorSpatial,
    ) -> Result<()> {
        ensure!(
            spatial.parent.is_none(),
            "claimed orientation requires an unattached player"
        );
        spatial.local.matrix =
            cyrus_world::transform::Matrix::orientation(spatial.local.wrapped_angles());
        spatial.effective = Some(spatial.local);
        Ok(())
    }

    fn update_claimed_bank(
        &mut self,
        id: super::ScriptActorId,
        turned: i64,
        running: bool,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let spatial = self
            .spatial
            .as_mut()
            .context("claimed bank spatial registry unavailable")?
            .actor_mut(index)?;
        let roll = (spatial.local.angles[2] & 2047) as u16;
        spatial.local.angles[2] = i32::from(crate::player::turn::lean(roll, turned, running));
        Self::rebuild_claimed_orientation(spatial)
    }

    /// Wall response may project displacement and change heading. A grounded mod claim owns
    /// facing independently of travel, so retain its heading after collision. Scripted states,
    /// ledges, sliding, jumps, death and dialogue retain their own orientation.
    pub(super) fn restore_claimed_facing(
        &mut self,
        id: super::ScriptActorId,
        claim: crate::player::input::LocomotionClaim,
    ) -> Result<()> {
        let control = self.actors[self.resolve(id)?]
            .control
            .as_ref()
            .context("claimed facing control unavailable")?;
        if control.living_state == LivingState::ORDINARY
            && control.slide_flag == 0
            && control.queued_motion == JumpMotion::NONE
            && control.falling_state == JumpMotion::NONE
            && !control.rope_attached
            && !control
                .script_control
                .contains(ScriptControl::HOOK_DISABLED)
            && self
                .globals
                .dialogue_state()
                .context("claimed facing dialogue state unavailable")?
                != 1
            && self.globals.menu_state() == 0
        {
            self.face_claimed_heading(id, claim)?;
        }
        Ok(())
    }

    /// Set an actor's heading (1/2048 turns) and refresh its transform.
    fn face_heading(&mut self, id: super::ScriptActorId, heading: u16) -> Result<()> {
        let index = self.resolve(id)?;
        let spatial = self
            .spatial
            .as_mut()
            .context("player heading spatial registry unavailable")?
            .actor_mut(index)?;
        let heading = i32::from(heading & 2047);
        if spatial.local.angles[1] != heading {
            spatial.local.angles[1] = heading;
            spatial.refresh_transform()?;
        }
        Ok(())
    }

    /// A mod's [`crate::player::input::PlayerRequests`] for the selected player, applied after
    /// the original controller ran this update: face the heading, then play the animation,
    /// replacing the current group at once when it interrupts.
    pub(super) fn apply_player_requests(
        &mut self,
        id: super::ScriptActorId,
        requests: crate::player::input::PlayerRequests,
        ticks: u32,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        if let Some(heading) = requests.heading {
            self.face_heading(id, heading)?;
        }
        let Some(play) = requests.animation else {
            return Ok(());
        };
        let index = self.resolve(id)?;
        let position = self.spatial(id)?.local.position;
        let surface = self.actor_surface(id)?;
        let event_context = super::effects::ActorEventContext::capture(self, id);
        let event_camera = &mut self.camera.state;
        let event_effects = &mut self.effects;
        let animation = self.actors[index]
            .animation
            .as_mut()
            .context("mod animation request: player animation unavailable")?;
        let mut dispatch = |sound| {
            if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                return event_context.dispatch(flags, event_camera.as_mut(), event_effects);
            }
            sounds(
                id,
                super::super::ScriptSound::Animation {
                    sound,
                    surface: Some(surface),
                    position: Some(position),
                },
            )
        };
        let frame = if play.interrupt {
            animation
                .playback
                .force_request_with_sounds(play.group, 0, ticks, &mut dispatch)
        } else {
            animation
                .playback
                .request_with_sounds(play.group, 0, ticks, &mut dispatch)
        }
        .with_context(|| format!("mod animation request: group {}", play.group))?;
        animation.frame = frame.or(animation.frame);
        Ok(())
    }

    /// One update of a mod's claimed locomotion: face the claimed heading, then, when it moves,
    /// request the animation of the travel direction relative to the facing (forward, backward
    /// or to a side, in the gait and stance) and cover the claimed distance along the travel
    /// heading at once: the animation only shows the movement, it does not gate it. The ordinary
    /// late stages resolve the translation against the ground and collision.
    fn run_claimed_locomotion(
        &mut self,
        id: super::ScriptActorId,
        claim: crate::player::input::LocomotionClaim,
        armed: bool,
        timing: crate::clock::ClockStep,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        use crate::player::input::Gait;
        let index = self.resolve(id)?;
        let before = self.spatial(id)?.local.wrapped_angles()[1];
        self.face_claimed_heading(id, claim)?;
        // The original's running lean: bank into a turn while running, relax otherwise. The
        // signed turn is positive to the right, which lowers the heading.
        let turned = i64::from(cyrus_world::heading::wrap(
            before.wrapping_sub(claim.heading).wrapping_add(1024),
        )) - 1024;
        let running = matches!(
            self.actors[index]
                .animation
                .as_ref()
                .and_then(|animation| animation.playback.current_group()),
            Some(AnimationGroup::RUN | AnimationGroup::RUN_TORCH)
        );
        self.update_claimed_bank(id, turned, running)?;
        // Q8 distance: map units per nominal update times the frame scale, which has eight
        // fractional bits. A NaN speed reads as zero.
        let distance = (claim.speed.clamp(0.0, 255.0) * timing.frame_scale as f32).round() as i32;
        if distance <= 0 {
            return Ok(());
        }
        // The travel direction relative to the facing, in quarter turns centred on forward, left
        // (headings grow to the left), backward and right.
        let relative = cyrus_world::heading::wrap(claim.travel.wrapping_sub(claim.heading));
        let quarter = (relative.wrapping_add(256) & 2047) / 512;
        let walk = claim.gait == Gait::Walk;
        // An armed player walks in the fight-run group and runs in the fight-forward group, as
        // the ordinary movement natives choose them; it backs off and circles in the fight groups.
        let (group, motion) = claimed_animation(quarter, armed, walk);
        let position = self.spatial(id)?.local.position;
        let surface = self.actor_surface(id)?;
        let event_context = super::effects::ActorEventContext::capture(self, id);
        let event_camera = &mut self.camera.state;
        let event_effects = &mut self.effects;
        let animation = self.actors[index]
            .animation
            .as_mut()
            .context("claimed locomotion animation unavailable")?;
        let frame = animation.playback.request_with_sounds(
            group,
            0,
            timing.nominal_ticks,
            &mut |sound| {
                if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                    return event_context.dispatch(flags, event_camera.as_mut(), event_effects);
                }
                sounds(
                    id,
                    super::super::ScriptSound::Animation {
                        sound,
                        surface: Some(surface),
                        position: Some(position),
                    },
                )
            },
        )?;
        animation.frame = frame.or(animation.frame);
        self.actors[index]
            .control
            .as_mut()
            .context("claimed locomotion control unavailable")?
            .motion_classification = motion;
        self.apply_claimed_motion(id, motion, claim.travel, distance)?;
        Ok(())
    }

    /// Invoke the selected player's zero-argument native hook synchronously.
    /// Ordinary script/task suppression applies before the controller callback.
    /// The VM retains native failures; its runtime is restored even on failure.
    pub fn run_player_native_hook(
        &mut self,
        id: super::ScriptActorId,
        controller: &mut dyn FnMut(&mut ScriptWorld) -> Result<()>,
    ) -> Result<bool> {
        let index = self.resolve(id)?;
        ensure!(
            self.selected_player_index() == Some(index),
            "player native hook requires selected player"
        );
        if let Some(error) = self.actors[index].failure() {
            anyhow::bail!("{error}");
        }
        let actor = &self.actors[index];
        let control = actor
            .control
            .as_ref()
            .context("player native hook control unavailable")?;
        if control
            .script_control
            .contains(ScriptControl::HOOK_DISABLED)
            || (self.updates.task_system
                && actor
                    .runtime
                    .as_ref()
                    .is_some_and(cyrus_soup::Runtime::has_unpaused_task))
        {
            return Ok(false);
        }
        let call = actor
            .native_hook
            .clone()
            .context("player native hook absent")?;
        ensure!(
            call.function == Native::PlayerMain
                && call.arguments.is_empty()
                && call.kind == cyrus_soup::program::CallKind::Function
                && call.target == cyrus_soup::program::Object::Me,
            "player native hook requires direct zero-argument playermain"
        );
        let mut runtime = self.actors[index]
            .runtime
            .take()
            .context("player native runtime absent")?;
        let result = runtime.invoke_native_hook(
            &call,
            &mut PlayerHookHost {
                world: self,
                controller,
            },
            &mut [],
        );
        self.actors[index].runtime = Some(runtime);
        result.map(|_| true)
    }

    /// Begin one selected-player update before default selection and animation.
    /// This owns the support-history decrement, independently of controller timers.
    /// A matching finish is required before beginning another update.
    pub fn begin_player_movement_update(
        &mut self,
        id: super::ScriptActorId,
        nominal_ticks: u32,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        ensure!(
            self.selected_player_index() == Some(index),
            "player movement update requires selected player"
        );
        ensure!(
            self.actors[index].animation.is_some(),
            "player movement update requires explicit role initialization"
        );
        self.spatial(id)
            .context("player movement update requires logical entry pose")?;
        let step_type = self.actors[index].attributes[Attribute::StepType];
        let startup =
            WalkingStartup::new(step_type).context("player movement: unsupported step type")?;
        let movement = self.actors[index]
            .player_movement
            .get_or_insert(PlayerMovement {
                startup,
                history: SupportHistory::new(0, 0),
                veto: 0,
                accepted_forward: None,
                latches: Default::default(),
            });
        ensure!(
            movement.accepted_forward.is_none(),
            "player movement update already active"
        );
        movement.history.begin_player_update(nominal_ticks);
        movement.accepted_forward = Some(false);
        Ok(())
    }

    /// Finish after continuation and late response. Rejected movement resets startup;
    /// accepted movement retains it even when the animation suppressed translation.
    pub fn finish_player_movement_update(&mut self, id: super::ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        let movement = self.actors[index]
            .player_movement
            .as_mut()
            .context("player movement update not begun")?;
        let accepted = movement
            .accepted_forward
            .take()
            .context("player movement update not active")?;
        movement.startup.finish_update(accepted);
        Ok(())
    }
    /// The selected player's scripted step check: the support query at the position one step
    /// ahead (`WalkForward`: `attr_forward_walk` plus the front body extent), behind (`WalkBackward`:
    /// `attr_backward_walk` plus the rear extent) or to the side (`MoveLeft`/`MoveRight`: `attr_side_speed`
    /// plus the lateral body extent), without moving the player. The admission is the forward
    /// walking admission applied to that probe, which is inferred.
    pub fn player_step_clear(
        &mut self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        direction: crate::script::locomotion::StepDirection,
    ) -> Result<bool> {
        use crate::script::locomotion::StepDirection::{Backward, Forward, Left, Right};
        let index = self.resolve(id)?;
        let shape = self.ordinary_collision_shape(id)?;
        let (attribute, extent, offset_axis, reverse) = match direction {
            Forward => (Attribute::ForwardWalk, shape.positive_extent[2], 2, false),
            Backward => (Attribute::BackwardWalk, shape.negative_extent[2], 2, true),
            Left => (Attribute::SideSpeed, shape.negative_extent[0], 0, true),
            Right => (Attribute::SideSpeed, shape.positive_extent[0], 0, false),
        };
        let step = i32::from(self.actors[index].attributes[attribute])
            .wrapping_add(extent)
            .wrapping_mul(256);
        let pose = self.spatial(id)?.local;
        let mut offset = [0; 3];
        offset[offset_axis] = if reverse { step.wrapping_neg() } else { step };
        let rotated = pose.matrix.transform(offset)?;
        let mut proposed = pose.position;
        proposed[0] = proposed[0].wrapping_add(rotated[0]);
        proposed[2] = proposed[2].wrapping_add(rotated[2]);
        let mut movement = self.actors[index]
            .player_movement
            .take()
            .context("player step check requires an active movement update")?;
        let result =
            self.query_player_forward_support(id, query, proposed, &mut movement.history, false);
        self.actors[index].player_movement = Some(movement);
        if matches!(result, Ok(false)) {
            direction.mark_blocked_response(
                self.actors[index]
                    .control
                    .as_mut()
                    .context("player step check control unavailable")?,
            );
        }
        result
    }

    /// Probe an ordinary selected player's proposed forward position against the
    /// retained mixed candidates. This never moves the actor. Completed support
    /// queries commit history and surface even when final forward admission fails.
    /// Equipment transitions retain forward movement (preservation engine/player.md).
    pub fn query_player_forward_support(
        &mut self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        proposed: [i32; 3],
        history: &mut SupportHistory,
        alternate_collision: bool,
    ) -> Result<bool> {
        use bevy::math::{Mat3, Vec3};
        use cyrus_collision::{
            collision_mesh::BodyProbe,
            collision_world::{RuntimeForwardQuery, RuntimeForwardSupport},
            ground::{FallbackProbe, GroundProbe, SupportSource},
        };
        self.require_collision_query(id, query.prepared, query.scene, query.animations)?;
        let actor = &self.actors[id.index];
        ensure!(
            self.selected_player_index() == Some(id.index),
            "world {} instance {}: forward query requires selected player",
            self.world,
            id.index
        );
        let control = actor
            .control
            .as_ref()
            .context("player forward control unavailable")?;
        ensure!(
            control.queued_motion == JumpMotion::NONE
                && control.falling_state == JumpMotion::NONE
                && control.slide_flag == 0
                && matches!(
                    control.living_state,
                    LivingState::ORDINARY
                        | LivingState::DRAWING_SWORD
                        | LivingState::SHEATHING_SWORD
                        | LivingState::LIGHTING_TORCH
                        | LivingState::DOUSING_TORCH
                )
                && control
                    .actions
                    .iter()
                    .all(|flags| flags & ActionWords::JUMPS == 0),
            "player forward query: ordinary grounded state required"
        );
        let collision = actor.attributes[Attribute::Collide];
        let spatial = self.spatial(id)?;
        ensure!(
            spatial.parent.is_none(),
            "attached player forward query unsupported"
        );
        let rows =
            cyrus_world::transform::Matrix::collision_orientation(spatial.local.wrapped_angles())
                .0
                .map(Vec3::from_array);
        let shape = self.ordinary_collision_shape(id)?;
        let spheres = shape
            .body
            .iter()
            .map(|sphere| {
                (
                    Vec3::from_array(sphere.center.map(|value| value as f32)),
                    sphere.radius as f32,
                )
            })
            .collect::<Vec<_>>();
        let position = proposed.map(i64::from);
        let ground = GroundProbe::new(position, shape.positive_extent[1], query.distance)?;
        let fallback = FallbackProbe::new(
            position,
            shape.center_offset,
            shape.positive_extent[1],
            history.ticks() != 0,
        )?;
        let terrain = query
            .scene
            .terrain
            .as_ref()
            .map(|terrain| {
                terrain
                    .sample(position)
                    .context("player forward query: terrain edge/water owner unavailable")
            })
            .transpose()?;
        let current_slope = cyrus_collision::collision_world::CurrentSlope::new(
            self.spatial(id)?.local.position.map(i64::from),
            position,
            shape.positive_extent[1],
            query.distance,
            || {
                query
                    .scene
                    .terrain
                    .as_ref()
                    .map(|terrain| {
                        terrain
                            .sample(self.spatial(id)?.local.position.map(i64::from))
                            .context("player forward query: terrain edge/water owner unavailable")
                    })
                    .transpose()
            },
        )?;
        let result = query.scene.static_collision.runtime_forward_support(
            &query.prepared.candidates,
            query
                .scene
                .actor_collision
                .as_ref()
                .context("player forward live geometry unavailable")?,
            &self.ordinary_collision_poses(query.prepared)?,
            RuntimeForwardQuery {
                body: BodyProbe {
                    position,
                    rotation: Mat3::from_cols(rows[0], rows[1], rows[2]).transpose(),
                    spheres: &spheres,
                    sidedness: query.sidedness,
                },
                ground: &ground,
                terrain,
                fallback: &fallback,
                // The steep-surface check is bypassed while the support-history counter runs.
                check_slope: (collision & 2 != 0 && !alternate_collision && history.ticks() == 0)
                    .then_some(cyrus_collision::collision_world::SlopeCheck(
                        current_slope.as_ref(),
                    )),
                excluded_candidate_type: None,
            },
        ).inspect_err(|error| {
            if log::log_enabled!(log::Level::Debug) {
                let model_records = self.actors.iter().enumerate().filter_map(|(index, actor)| {
                    actor.model.current.as_ref().map(|record| serde_json::json!({
                        "actor": index, "name": actor.name(), "position": record.position,
                        "matrix": record.pose.matrix.0, "radius": record.radius,
                        "static_model": actor.model.static_model,
                        "animation": record.animation.as_ref().map(|frame| (&frame.model, frame.frame)),
                    }))
                }).collect::<Vec<_>>();
                let diagnostic = forward_support_diagnostic(
                    shape, &query.prepared.candidates,
                    spatial.local.position, proposed, spatial.local.wrapped_angles(),
                    query.distance, query.sidedness, history.ticks(), model_records,
                );
                log::debug!("player forward support failed: {error:#}; inputs={diagnostic}");
            }
        })?;
        let RuntimeForwardSupport::Queried(support) = result else {
            return Ok(false);
        };
        let metadata = support
            .as_ref()
            .map(|support| match support.source() {
                SupportSource::Actor { actor, .. } => self
                    .actors
                    .get(actor)
                    .and_then(|actor| actor.model.collision_flags)
                    .context("player support live metadata unavailable"),
                source => query.scene.static_collision.support_metadata(source),
            })
            .transpose()?;
        history.finish_query(metadata, true);
        if collision & 4 != 0 {
            let previous = self.actor_surface(id)?;
            let surface = support
                .as_ref()
                .map(|support| query.scene.support_surface(support, position))
                .transpose()?
                .unwrap_or_default();
            self.set_actor_surface(id, surface)?;
            self.surface_veto = Some(matches!(surface, Surface::LAVA | Surface::GLOOP));
            if previous != surface {
                let effect_height = self.transition_effect_height(
                    id,
                    support.as_ref(),
                    query.scene.settings.standing_height,
                )?;
                let effect_position = if previous.is_water()
                    || surface.is_water()
                    || previous == Surface::LAVA
                    || surface == Surface::LAVA
                {
                    self.surface_effect_position(id, effect_height)?
                } else {
                    None
                };
                self.transient
                    .pending_surface_transitions
                    .push(super::SurfaceTransition {
                        previous,
                        returned: surface,
                        stored: surface,
                        sound_position: Some(self.sight_position(id.index)?),
                        animation: super::SurfaceAnimationRequest::Captured(
                            self.surface_transition_animation(id, previous, surface)?,
                        ),
                        effect: super::SurfaceEffectPlacement::Captured {
                            position: effect_position,
                        },
                    });
            }
        }
        match support {
            None => Ok(false),
            Some(support) => Ok(crate::player::support::allows_forward(
                &support,
                collision,
                i32::from(
                    self.surface_veto
                        .context("player forward shared surface veto unavailable")?,
                ),
            )),
        }
    }

    /// Execute the admitted walking stage against mixed runtime candidates.
    /// `continuation` preserves pending idle selection by avoiding another group
    /// request. The caller invokes continuation only if the native stage did not
    /// already accept forward movement, and owns late collision/startup cleanup.
    pub fn advance_player_walking(
        &mut self,
        id: super::ScriptActorId,
        query: super::ground::OrdinaryGroundQuery<'_>,
        timing: crate::clock::ClockStep,
        continuation: bool,
        sounds: &mut dyn FnMut(super::ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<bool> {
        use bevy::math::{Mat3, Vec3};
        self.require_collision_query(id, query.prepared, query.scene, query.animations)?;
        ensure!(
            self.selected_player_index() == Some(id.index),
            "walking stage requires selected player"
        );
        // With the animation system off (the `animation` cheat at zero; preservation PR #311,
        // cheats.md) the request routines do
        // nothing and the group stays where it is: a key-driven walk still advances by the startup
        // distance, and the group-driven continuation has no walk group to follow.
        let animated = self.updates.animation_system;
        if !animated && continuation {
            return Ok(false);
        }
        let control = self.actors[id.index]
            .control
            .as_ref()
            .context("walking control unavailable")?;
        if control.queued_motion != JumpMotion::NONE
            || control.falling_state != JumpMotion::NONE
            || control.living_state.is_ledge()
        {
            return Ok(false);
        }
        let mut definition = query
            .scene
            .definition
            .as_ref()
            .context("walking definition unavailable")?
            .clone();
        let attributes = &self.actors[id.index].attributes;
        if let Ok(shape) = self.ordinary_collision_shape(id) {
            definition.positive_extent = shape.positive_extent;
        }
        definition.forward_walk = attributes[Attribute::ForwardWalk];
        definition.forward_speed = attributes[Attribute::ForwardSpeed];
        definition.step_type = attributes[Attribute::StepType];
        ensure!(
            definition.step_type == 1,
            "walking live step type unsupported"
        );
        let accepted = self.actors[id.index]
            .player_movement
            .as_ref()
            .and_then(|movement| movement.accepted_forward)
            .context("walking stage requires an active player movement update")?;
        if accepted {
            return Ok(true);
        }
        let mut movement = self.actors[id.index]
            .player_movement
            .take()
            .expect("prepared movement");
        let result = (|| -> Result<bool> {
            if animated {
                let animation = self.actors[id.index]
                    .animation
                    .as_ref()
                    .context("walking animation unavailable")?;
                if continuation && animation.playback.current_group() != Some(AnimationGroup::WALK)
                {
                    return Ok(false);
                }
            }
            let pose = self.spatial(id)?.local;
            let rows = pose.matrix.0.map(Vec3::from_array);
            let rotation = Mat3::from_cols(rows[0], rows[1], rows[2]).transpose();
            let probe = definition.forward_probe(
                definition.positive_extent,
                pose.position.map(i64::from),
                rotation,
            )?;
            let mut proposed = [0; 3];
            for axis in 0..3 {
                proposed[axis] =
                    i32::try_from(probe[axis]).context("walking probe outside Q8 range")?;
            }
            if !self.query_player_forward_support(
                id,
                query,
                proposed,
                &mut movement.history,
                false,
            )? {
                return Ok(false);
            }
            self.actors[id.index]
                .control
                .as_mut()
                .context("walking control unavailable")?
                .motion_classification = MotionDirection::WALK_FORWARD;
            let surface = self.actor_surface(id)?;
            let event_context = super::effects::ActorEventContext::capture(self, id);
            let event_camera = &mut self.camera.state;
            let event_effects = &mut self.effects;
            let distance = if !animated {
                movement.startup.advance(
                    definition.forward_walk,
                    definition.forward_speed,
                    timing.frame_scale,
                    true,
                )
            } else if continuation {
                let animation = self.actors[id.index]
                    .animation
                    .as_mut()
                    .expect("validated animation");
                movement.startup.advance(
                    definition.forward_walk,
                    definition.forward_speed,
                    timing.frame_scale,
                    !animation.playback.translation_suppressed(),
                )
            } else {
                let animation = self.actors[id.index]
                    .animation
                    .as_mut()
                    .expect("validated animation");
                let Some(step) = movement.startup.request(
                    &mut animation.playback,
                    &definition,
                    timing.frame_scale,
                    timing.nominal_ticks,
                    &mut |sound| {
                        if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                            return event_context.dispatch(
                                flags,
                                event_camera.as_mut(),
                                event_effects,
                            );
                        }
                        sounds(
                            id,
                            super::super::ScriptSound::Animation {
                                sound,
                                surface: Some(surface),
                                position: Some(pose.position),
                            },
                        )
                    },
                )?
                else {
                    return Ok(false);
                };
                animation.frame = step.frame.or(animation.frame);
                step.distance
            };
            self.apply_ordinary_directional_motion(
                id,
                6,
                i32::try_from(distance).context("walking distance outside i32")?,
            )?;
            movement.accepted_forward = Some(true);
            Ok(true)
        })();
        self.actors[id.index].player_movement = Some(movement);
        result
    }

    /// Execute one caller-admitted update. Entry coordinates are supplied only for
    /// an explicit new presentation entry; subsequent updates use the logical pose.
    pub(crate) fn explicit_grounded_step(
        &mut self,
        scene: &PlayerScene,
        data: &Animations,
        tick: &GroundedTick,
        entry: Option<&PlayerPose>,
        sounds: &mut dyn FnMut(AnimationSound, Surface, [i64; 3]) -> Result<()>,
    ) -> Result<GroundedPresentation> {
        let index = self.resolve(tick.actor)?;
        ensure!(
            self.selected_player_index() == Some(index),
            "world {} instance {index}: grounded update requires the logical player",
            self.world
        );
        ensure!(
            scene.world == self.world
                && data.world == self.world
                && data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} player update: scene/animation content mismatch",
            self.world
        );
        ensure!(
            tick.rotation.is_finite(),
            "player update: nonfinite rotation"
        );
        ensure!(
            self.actors[index]
                .player_movement
                .as_ref()
                .is_none_or(|movement| movement.accepted_forward.is_none()),
            "explicit grounded step conflicts with an active player movement update"
        );
        let definition = scene
            .definition
            .as_ref()
            .context("player definition unavailable")?;
        let live_extent = self
            .ordinary_collision_shape(tick.actor)
            .ok()
            .map(|shape| LiveBounds {
                positive_extent: shape.positive_extent,
                center_offset: shape.center_offset,
            });
        if self.spatial.is_none() {
            self.prepare_spatial()?;
        }
        if let Some(entry) = entry {
            let mut position = [0; 3];
            for (axis, value) in entry.position.into_iter().enumerate() {
                position[axis] = i32::try_from(value).with_context(|| {
                    format!("player entry axis {axis}: Q8 position outside i32")
                })?;
            }
            self.spatial
                .as_mut()
                .context("player spatial registry unavailable")?
                .place_player(
                    index,
                    &self.actors[index],
                    position,
                    [0, entry.heading, 0],
                    true,
                )?;
            self.actors[index].player_movement = None;
        }
        let initial_position = self.spatial(tick.actor)?.local.position.map(i64::from);
        let initial_surface = self.actor_surface(tick.actor)?;
        if self.actors[index].player_movement.is_none() {
            self.actors[index].player_movement = Some(PlayerMovement {
                startup: WalkingStartup::new(definition.step_type)
                    .context("player step: unsupported step type")?,
                history: SupportHistory::new(0, 0),
                veto: 0,
                accepted_forward: None,
                latches: Default::default(),
            });
        }
        self.player_animation(tick.actor, data, tick.nominal_ticks, &mut |sound| {
            sounds(sound, initial_surface, initial_position)
        })?;

        let spatial = self
            .spatial
            .as_mut()
            .context("player spatial registry unavailable")?
            .actor_mut(index)?;
        ensure!(
            spatial.parent.is_none(),
            "attached grounded player unsupported"
        );
        spatial.snapshot();
        let actor = &mut self.actors[index];
        let movement = actor
            .player_movement
            .as_mut()
            .context("player movement unavailable")?;
        let animation = actor
            .animation
            .as_mut()
            .context("player animation unavailable")?;
        let mut walk = GroundedWalk {
            position: initial_position,
            surface: initial_surface,
            startup: movement.startup,
        };
        let mut input = GroundedUpdate {
            motion: ForwardWalk {
                heading: spatial.local.wrapped_angles()[1],
                frame_scale: tick.frame_scale,
                nominal_ticks: tick.nominal_ticks,
            },
            walk: tick.walk,
        };
        let result = (|| -> Result<Option<ModelFrame>> {
            if let Some(frame) = grounded::advance_animation(
                scene,
                tick.nominal_ticks,
                &mut movement.history,
                &mut animation.playback,
                &mut |sound| sounds(sound, walk.surface, walk.position),
            )? {
                animation.frame = Some(frame);
            }
            let mut frame = animation
                .frame
                .map(|frame| data.resolve_frame("CYRUS", frame))
                .transpose()?;
            let candidates = scene.candidates(
                tick.view,
                walk.position,
                frame.as_ref().map(|frame| frame.model.as_str()),
            )?;
            let query = StaticGroundQuery {
                scene,
                candidates: &candidates,
                rotation: tick.rotation,
                collision_attribute: tick.collision_attribute,
                alternate_collision: tick.alternate_collision,
                sidedness: tick.sidedness,
                surface_update: tick.surface_update,
                bounds: live_extent,
            };
            if let Some(reference) = walk.move_grounded(
                &query,
                &mut input,
                (&mut movement.history, &mut movement.veto),
                &mut animation.playback,
                sounds,
            )? {
                animation.frame = Some(reference);
                frame = Some(data.resolve_frame("CYRUS", reference)?);
            }
            Ok(frame)
        })();
        // Support and receiver mutations precede fallible transition effects.
        movement.startup = walk.startup;
        actor.surface = Some(walk.surface);
        let mut position = [0; 3];
        for (axis, value) in walk.position.into_iter().enumerate() {
            position[axis] = i32::try_from(value)
                .with_context(|| format!("player update axis {axis}: Q8 position outside i32"))?;
        }
        spatial.local.position = position;
        spatial.local.angles[1] = i32::from(input.motion.heading);
        let frame = result?;
        spatial.refresh_player_transform()?;
        Ok(GroundedPresentation {
            pose: PlayerPose {
                position: walk.position,
                heading: input.motion.heading,
            },
            frame,
            surface: walk.surface,
        })
    }
}

struct PlayerHookHost<'a, 'b> {
    world: &'a mut ScriptWorld,
    controller: &'b mut dyn FnMut(&mut ScriptWorld) -> Result<()>,
}

impl cyrus_soup::Host for PlayerHookHost<'_, '_> {
    fn call(
        &mut self,
        target: &cyrus_soup::Target,
        kind: cyrus_soup::program::CallKind,
        function: Native,
        arguments: &[cyrus_soup::Argument],
        _: cyrus_soup::Invocation,
        _: &mut [i32],
    ) -> Result<cyrus_soup::CallResult> {
        ensure!(
            target == &cyrus_soup::Target::Me
                && kind == cyrus_soup::program::CallKind::Function
                && function == Native::PlayerMain
                && arguments.is_empty(),
            "player native hook received an unexpected call"
        );
        (self.controller)(self.world)?;
        Ok(cyrus_soup::CallResult::CompleteWithoutValue)
    }

    fn poll(
        &mut self,
        _: u64,
        _: &[cyrus_soup::Argument],
        _: cyrus_soup::Invocation,
        _: &mut [i32],
    ) -> Result<bool> {
        anyhow::bail!("player native hook cannot poll tasks")
    }

    fn end(&mut self, _: cyrus_soup::Thread) -> Result<()> {
        anyhow::bail!("player native hook cannot end a script body")
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct PlayerMovementSnapshot {
    phase: u8,
    support_ticks: u32,
    support_metadata: u8,
    veto: i32,
    accepted_forward: Option<bool>,
}
impl PlayerMovement {
    pub(super) fn snapshot(&self) -> PlayerMovementSnapshot {
        PlayerMovementSnapshot {
            phase: self.startup.snapshot_phase(),
            support_ticks: self.history.ticks(),
            support_metadata: self.history.metadata(),
            veto: self.veto,
            accepted_forward: self.accepted_forward,
        }
    }

    pub(super) fn from_snapshot(snapshot: PlayerMovementSnapshot) -> Result<Self> {
        Ok(Self {
            startup: WalkingStartup::from_snapshot_phase(snapshot.phase)?,
            history: SupportHistory::new(snapshot.support_ticks, snapshot.support_metadata),
            veto: snapshot.veto,
            accepted_forward: snapshot.accepted_forward,
            latches: Default::default(),
        })
    }
}

/// Whether the held walk key steps through the scripted `WalkForward` helper: an armed stance (group
/// 31) and deep water (where it becomes `MoveForward`) do; the unarmed dry walk is
/// the controller's own walking stage.
fn walk_forward_is_scripted(armed: bool, surface: cyrus_assets::surface::Surface) -> bool {
    armed || surface.is_deep_water()
}

/// Directional jump entry replaces the step helper before the common arbitration.
/// Follows preservation player.md "Ordinary controller dispatch".
fn jump_replaces_movement(
    held: &crate::player::input::PlayerInput,
    holding_weapon: bool,
    group: Option<AnimationGroup>,
) -> bool {
    if held.walk || !held.jump || !(held.forward || held.backward) {
        return false;
    }
    if holding_weapon {
        return !held.action;
    }
    if held.forward {
        !matches!(group, Some(AnimationGroup::RUN | AnimationGroup::RUN_TORCH))
    } else {
        !matches!(
            group,
            Some(AnimationGroup::RUN_BACKWARD | AnimationGroup::WALK_BACKWARD_TORCH)
        )
    }
}

/// The jump entry the key arbitration starts refuses while the player is in deep water or in `anim_fight_land`, `anim_fight_land_attack`, `anim_fight_land_right` or `anim_fight_land_left` (preservation player.md "Jump-key arbitration").
fn jump_key_refused(
    surface: cyrus_assets::surface::Surface,
    group: Option<AnimationGroup>,
) -> bool {
    surface.is_deep_water()
        || matches!(
            group,
            Some(
                AnimationGroup::FIGHT_LAND
                    | AnimationGroup::FIGHT_LAND_ATTACK
                    | AnimationGroup::FIGHT_LAND_RIGHT
                    | AnimationGroup::FIGHT_LAND_LEFT
            )
        )
}

/// The airborne controller's writes: forward steering of queued motion 1 in `anim_jump_start` and `anim_jump_start_torch`,
/// the falling jump key's clearing of the companion motion byte, and the jump-key arbitration.
fn steer_airborne(
    control: &mut super::ActorControlState,
    group: Option<AnimationGroup>,
    held: &crate::player::input::PlayerInput,
    rope_jump_latched: bool,
) {
    if held.forward
        && control.queued_motion.kind() == JumpMotion::STANDING
        && matches!(
            group,
            Some(AnimationGroup::JUMP_START | AnimationGroup::JUMP_START_TORCH)
        )
    {
        control.queued_motion = JumpMotion::FORWARD;
    }
    if held.jump {
        // The retained rope jump latch protects the regrab countdown while falling.
        if control.falling_state != JumpMotion::NONE && !rope_jump_latched {
            control.rope_wait = 0;
        }
        if control
            .actions
            .iter()
            .all(|byte| byte & ActionWords::JUMP_RIGHT == 0)
        {
            for byte in control.actions.iter_mut() {
                *byte &= !3;
            }
        }
    }
}

/// The animation group and motion classification of a claimed travel: the quarter turn of the
/// travel heading relative to the facing (0 forward, 1 left, 2 backward, 3 right), the stance
/// and the gait.
fn claimed_animation(quarter: u16, armed: bool, walk: bool) -> (AnimationGroup, MotionDirection) {
    match (quarter, armed) {
        (0, false) if walk => (AnimationGroup::WALK, MotionDirection::WALK_FORWARD),
        (0, false) => (AnimationGroup::RUN, MotionDirection::FORWARD),
        (0, true) if walk => (AnimationGroup::FIGHT_RUN, MotionDirection::WALK_FORWARD),
        (0, true) => (AnimationGroup::FIGHT_FORW, MotionDirection::FORWARD),
        (2, false) if walk => (
            AnimationGroup::WALK_BACKWARD,
            MotionDirection::WALK_BACKWARD,
        ),
        (2, false) => (AnimationGroup::RUN_BACKWARD, MotionDirection::BACKWARD),
        (2, true) => (AnimationGroup::FIGHT_BACK, MotionDirection::BACKWARD),
        (1, false) => (AnimationGroup::STEP_LEFT, MotionDirection::LEFT),
        (1, true) => (AnimationGroup::FIGHT_CIRCLE_LEFT, MotionDirection::LEFT),
        (_, false) => (AnimationGroup::STEP_RIGHT, MotionDirection::RIGHT),
        (_, true) => (AnimationGroup::FIGHT_CIRCLE_RIGHT, MotionDirection::RIGHT),
    }
}

/// The first point where the segment crosses the terrain surface, with the surface normal:
/// the sign change of the segment's height over the terrain's between the ends, then a
/// bisection to a tenth of a map unit.
fn terrain_crossing(
    terrain: &cyrus_collision::ground::TerrainGround,
    probe: crate::player::input::Probe,
) -> Option<crate::player::input::ProbeHit> {
    let at = |t: f32| -> Option<(f32, [f32; 3])> {
        let p: [f32; 3] = std::array::from_fn(|axis| {
            probe.start[axis] + (probe.end[axis] - probe.start[axis]) * t
        });
        let runtime = p.map(|v| (f64::from(v) * 256.0) as i64);
        Some((p[1] - terrain.sample(runtime)?.height as f32, p))
    };
    let (Some((first, _)), Some((last, _))) = (at(0.0), at(1.0)) else {
        return None;
    };
    if (first <= 0.0) == (last <= 0.0) {
        return None;
    }
    let (mut near, mut far) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let middle = (near + far) / 2.0;
        match at(middle) {
            Some((above, _)) if (above <= 0.0) == (first <= 0.0) => near = middle,
            _ => far = middle,
        }
    }
    let (_, point) = at(far)?;
    let support = terrain.sample(point.map(|v| (f64::from(v) * 256.0) as i64))?;
    let length = support
        .normal
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt()
        .max(1.0);
    Some(crate::player::input::ProbeHit {
        point,
        normal: support.normal.map(|v| (f64::from(v) / length) as f32),
    })
}

#[allow(clippy::too_many_arguments)] // One diagnostic mirrors one complete query boundary.
fn forward_support_diagnostic(
    shape: &super::ground::OrdinaryCollisionShape,
    candidates: &cyrus_collision::candidates::CollisionCandidates,
    current: [i32; 3],
    proposed: [i32; 3],
    angles: [u16; 3],
    distance: u32,
    sidedness: bool,
    history_ticks: u32,
    model_records: Vec<serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "current_q8": current, "proposed_q8": proposed, "angles": angles,
        "positive_extent": shape.positive_extent, "negative_extent": shape.negative_extent,
        "total_extent": shape.total_extent, "center_offset": shape.center_offset,
        "body": shape.body.iter().map(|sphere| (sphere.center, sphere.radius)).collect::<Vec<_>>(),
        "additional": shape.additional.as_ref().map(|sphere| (sphere.center, sphere.radius)),
        "distance": distance, "sidedness": sidedness, "history_ticks": history_ticks,
        "candidates": format!("{candidates:?}"), "model_records": model_records,
    })
}

#[cfg(test)]
mod airborne_tests {
    use super::*;
    use crate::player::input::PlayerInput;

    #[test]
    fn forward_failure_diagnostic_retains_query_inputs_in_order() {
        use super::super::ground::{BoundsRecord, OrdinaryCollisionShape, RetainedBounds};
        use cyrus_collision::candidates::{
            CandidateOwner, CollisionCandidates, FaceCandidate, ModelInstance,
        };
        let bounds = BoundsRecord {
            positive_extent: [11, 22, 33],
            negative_extent: [4, 5, 6],
            total_extent: [15, 27, 39],
            center_offset: [7, 8, 9],
        };
        let shape = OrdinaryCollisionShape {
            positive_extent: bounds.positive_extent,
            negative_extent: bounds.negative_extent,
            total_extent: bounds.total_extent,
            center_offset: bounds.center_offset,
            retained: RetainedBounds {
                primary: bounds,
                secondary: None,
                tertiary: None,
            },
            body: vec![],
            additional: None,
        };
        let candidates = CollisionCandidates {
            faces: [9, 2]
                .map(|index| FaceCandidate {
                    model: ModelInstance::Runtime(index),
                    owner: CandidateOwner::Actor(index),
                    collision_flags: 0,
                    candidate_type: 0x20,
                })
                .to_vec(),
            actors: vec![],
        };
        let value = forward_support_diagnostic(
            &shape,
            &candidates,
            [1, 2, 3],
            [4, 5, 6],
            [0, 528, 0],
            50,
            false,
            0,
            vec![serde_json::json!({"actor": 9, "position": [7, 8, 9]})],
        );
        assert_eq!(value["positive_extent"], serde_json::json!([11, 22, 33]));
        assert_eq!(value["current_q8"], serde_json::json!([1, 2, 3]));
        assert_eq!(value["proposed_q8"], serde_json::json!([4, 5, 6]));
        assert_eq!(value["angles"], serde_json::json!([0, 528, 0]));
        assert_eq!(value["model_records"][0]["actor"], 9);
        assert_eq!(value["candidates"], format!("{candidates:?}"));
    }

    #[test]
    fn directional_jump_replaces_only_the_documented_movement_helpers() {
        for (forward, group, replaces) in [
            (true, AnimationGroup::RUN, false),
            (true, AnimationGroup::RUN_TORCH, false),
            (true, AnimationGroup::HAND_PLANT_LEDGE, true),
            (false, AnimationGroup::RUN_BACKWARD, false),
            (false, AnimationGroup::WALK_BACKWARD_TORCH, false),
            (false, AnimationGroup::WALK_BACKWARD, true),
        ] {
            let held = PlayerInput {
                forward,
                backward: !forward,
                jump: true,
                ..Default::default()
            };
            assert_eq!(jump_replaces_movement(&held, false, Some(group)), replaces);
            assert!(!jump_replaces_movement(
                &PlayerInput { walk: true, ..held },
                false,
                Some(group)
            ));
            assert!(!jump_replaces_movement(
                &PlayerInput {
                    jump: false,
                    ..held
                },
                false,
                Some(group)
            ));
            assert!(jump_replaces_movement(&held, true, Some(group)));
            assert!(!jump_replaces_movement(
                &PlayerInput {
                    action: true,
                    ..held
                },
                true,
                Some(group)
            ));
        }
    }

    #[test]
    fn forward_steers_queued_motion_in_the_fall_groups_only() {
        let held = PlayerInput {
            forward: true,
            ..Default::default()
        };
        let mut control = super::super::ActorControlState {
            queued_motion: JumpMotion::from_byte(0x81),
            ..Default::default()
        };
        steer_airborne(&mut control, Some(AnimationGroup::RUN_TORCH), &held, false);
        assert_eq!(control.queued_motion, JumpMotion::from_byte(0x81));
        steer_airborne(&mut control, Some(AnimationGroup::JUMP_START), &held, false);
        assert_eq!(control.queued_motion, JumpMotion::FORWARD);
    }

    #[test]
    fn the_walk_key_steps_through_the_helper_when_armed_or_swimming() {
        assert!(super::walk_forward_is_scripted(true, Surface::UNKNOWN));
        assert!(super::walk_forward_is_scripted(false, Surface::DEEPWATER));
        assert!(super::walk_forward_is_scripted(
            false,
            Surface::SCAPEDEEPWATER
        ));
        assert!(!super::walk_forward_is_scripted(false, Surface::UNKNOWN));
        assert!(!super::walk_forward_is_scripted(false, Surface::SCAPEWATER));
    }

    #[test]
    fn the_jump_key_entry_is_refused_in_deep_water_and_landing_groups() {
        assert!(super::jump_key_refused(
            Surface::SCAPEDEEPWATER,
            Some(AnimationGroup::SWIM_IDLE)
        ));
        assert!(super::jump_key_refused(Surface::DEEPWATER, None));
        assert!(super::jump_key_refused(
            Surface::UNKNOWN,
            Some(AnimationGroup::FIGHT_LAND_RIGHT)
        ));
        assert!(!super::jump_key_refused(
            Surface::WATER,
            Some(AnimationGroup::SWIM_IDLE)
        ));
        assert!(!super::jump_key_refused(
            Surface::UNKNOWN,
            Some(AnimationGroup::RUN)
        ));
    }

    #[test]
    fn the_jump_key_clears_companion_motion_and_the_low_directional_bits() {
        let held = PlayerInput {
            jump: true,
            ..Default::default()
        };
        let mut control = super::super::ActorControlState {
            falling_state: JumpMotion::STANDING,
            rope_wait: 5,
            actions: [6, 0x82].into(),
            ..Default::default()
        };
        steer_airborne(&mut control, None, &held, false);
        assert_eq!(
            (control.rope_wait, <[u32; 2]>::from(control.actions)),
            (0, [4, 0x80])
        );
        control.rope_wait = 24;
        steer_airborne(&mut control, None, &held, true);
        assert_eq!(control.rope_wait, 24);
        control.actions = [1, 0].into();
        steer_airborne(&mut control, None, &held, false);
        assert_eq!(<[u32; 2]>::from(control.actions), [1, 0]);
    }
}
