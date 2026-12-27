//! Obstacle motion transitions follow preservation's ordinary forward wrapper.
use super::{ScriptActorId, ScriptWorld, obstacle::OrdinaryObstacleQuery};
use crate::script::JumpMotion;
use crate::script::LivingState;
use anyhow::{Context, Result, ensure};
use cyrus_soup::{AnimationGroup, Attribute};

/// Current motion bytes and weapon predicate for a single original transition.
/// Logical Y is Q8; `attr_jump_height` is its unsigned installed map-unit offset.
#[derive(Clone, Copy, Debug)]
pub struct ObstacleTransitionInput {
    pub living_state: LivingState,
    pub falling_state: JumpMotion,
    pub queued_motion: JumpMotion,
    pub logical_y: i32,
    pub fall_attribute: u8,
    pub holding_weapon: bool,
    pub current_group: Option<AnimationGroup>,
}

/// Newly started fall bookkeeping. The group is a forced request, not a default.
#[derive(Debug, PartialEq, Eq)]
pub struct ObstacleFallStart {
    pub origin_y: i32,
    pub timer: u8,
    pub force_group: Option<AnimationGroup>,
}

/// Original byte writes and newly added result bits. Unmentioned bookkeeping
/// retains its previous value; the host ORs these bits into existing flags.
#[derive(Debug, PartialEq, Eq)]
pub struct ObstacleTransition {
    pub living_state: LivingState,
    pub falling_state: JumpMotion,
    pub queued_motion: JumpMotion,
    pub body_response_flags: crate::script::CollisionFlags,
    pub clear_motion_vector: bool,
    pub fall_start: Option<ObstacleFallStart>,
}

fn interrupted(living: LivingState, queued: JumpMotion) -> bool {
    living.is_bounce() || queued == JumpMotion::ROPE
}

/// Compute the original state transition. State fifteen does nothing. Ordinary
/// grounded state zero with neither queued nor falling motion also stays put.
pub fn ordinary_obstacle_transition(input: ObstacleTransitionInput) -> Option<ObstacleTransition> {
    if input.living_state == LivingState::HANGING {
        return None;
    }
    let clear = interrupted(input.living_state, input.queued_motion);
    let living = if clear {
        LivingState::ORDINARY
    } else {
        input.living_state
    };
    let queued = if clear {
        JumpMotion::STANDING
    } else {
        input.queued_motion
    };
    let mut result = ObstacleTransition {
        living_state: living,
        falling_state: input.falling_state,
        queued_motion: queued,
        body_response_flags: crate::script::CollisionFlags::default(),
        clear_motion_vector: clear,
        fall_start: None,
    };
    if queued == JumpMotion::NONE {
        if input.falling_state != JumpMotion::NONE {
            result.body_response_flags = crate::script::CollisionFlags::PREMETURE_FALL;
            result.falling_state =
                JumpMotion::STANDING.with_arms_raised(input.falling_state.arms_raised());
        }
    } else {
        result.body_response_flags = crate::script::CollisionFlags::PREMETURE_JUMP_END;
        result.falling_state = JumpMotion::STANDING.with_arms_raised(queued.arms_raised());
        result.queued_motion = JumpMotion::NONE;
        result.fall_start = Some(ObstacleFallStart {
            origin_y: input
                .logical_y
                .wrapping_add(i32::from(input.fall_attribute) * 256),
            timer: 30,
            force_group: if result.falling_state.arms_raised() {
                Some(AnimationGroup::FALL_UP_ARMS)
            } else if !input.holding_weapon {
                Some(AnimationGroup::FALL)
            } else if input.current_group != Some(AnimationGroup::FIGHT_FALL) {
                Some(AnimationGroup::FIGHT_FALL)
            } else {
                None
            },
        });
    }
    Some(result)
}

/// Caller-established wrapper globals. Auto-grab is true only for installed
/// setting value one. None explicitly establishes that no selected player is
/// in this registry. Ticks reuse the current shared animation increment.
#[derive(Clone, Copy, Debug)]
pub struct ObstacleEnvironment {
    pub selected_player: Option<ScriptActorId>,
    pub auto_grab: bool,
    pub item_system_ready: bool,
    pub shell_execution: bool,
    pub ticks: u32,
}

impl ScriptWorld {
    /// Commit one motion transition and any forced animation through the actor's
    /// synchronous sound path. Static models and disabled animation skip requests.
    /// Existing fall bookkeeping is untouched unless queued motion starts a fall.
    pub fn apply_ordinary_obstacle_transition(
        &mut self,
        id: ScriptActorId,
        data: &cyrus_assets::animation::Animations,
        environment: ObstacleEnvironment,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        self.require_model_identity(data)?;
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        ensure!(
            actor.ordinary_collision_role(),
            "world {} instance {index}: ordinary obstacle transition object path unavailable",
            self.world
        );
        let control = actor
            .control
            .as_ref()
            .context("ordinary obstacle transition control unavailable")?;
        let group = actor
            .animation
            .as_ref()
            .and_then(|animation| animation.playback.current_group());
        let living = if interrupted(control.living_state, control.queued_motion) {
            LivingState::ORDINARY
        } else {
            control.living_state
        };
        let (holding, _, _) = super::super::activation::weapon_predicates(
            living,
            actor
                .animation
                .as_ref()
                .map(|_| super::super::ActivationAnimation { group }),
            control.combat_death_default.is_some(),
            control.weapon_drawn,
            actor.attributes[Attribute::HoldingWeapon],
            environment.item_system_ready,
            environment.shell_execution,
        );
        let Some(transition) = ordinary_obstacle_transition(ObstacleTransitionInput {
            living_state: control.living_state,
            falling_state: control.falling_state,
            queued_motion: control.queued_motion,
            logical_y: self.spatial(id)?.local.position[1],
            fall_attribute: actor.attributes[Attribute::JumpHeight],
            holding_weapon: holding,
            current_group: group,
        }) else {
            return Ok(());
        };
        let animated = match data.actor(actor.name())?["model_load_path"].as_str() {
            Some("animation_table") => true,
            Some("static" | "none") => false,
            path => anyhow::bail!(
                "world {} instance {index}: obstacle model load path {path:?} unavailable",
                self.world
            ),
        };
        let position = super::animation_sound_position(self.spatial.as_ref(), index);
        let event_context = super::effects::ActorEventContext::capture(self, id);
        let event_camera = &mut self.camera.state;
        let event_effects = &mut self.effects;
        let actor = &mut self.actors[index];
        let control = actor
            .control
            .as_mut()
            .context("ordinary obstacle transition control unavailable")?;
        control.living_state = transition.living_state;
        control.falling_state = transition.falling_state;
        control.queued_motion = transition.queued_motion;
        control.last_collide |= transition.body_response_flags;
        if transition.clear_motion_vector {
            control.motion_vector = [0; 3];
        }
        if let Some(fall) = transition.fall_start {
            control.fall_origin_y = fall.origin_y;
            control.fall_timer = fall.timer;
            if let Some(group) = fall
                .force_group
                .filter(|_| self.updates.animation_system && animated)
            {
                let animation = actor.animation.as_mut().with_context(|| {
                    format!(
                        "world {} instance {index}: obstacle animation receiver not prepared",
                        self.world
                    )
                })?;
                let surface = actor.surface;
                let result = animation.playback.force_request_with_sounds(
                    group,
                    0,
                    environment.ticks,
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
                                surface,
                                position,
                            },
                        )
                    },
                );
                match result {
                    Ok(frame) => animation.frame = frame.or(animation.frame),
                    Err(error) => {
                        let message = format!(
                            "world {} instance {index} obstacle animation: {error:#}",
                            self.world
                        );
                        actor.animation_failure = Some(message.clone());
                        anyhow::bail!(message);
                    }
                }
            }
        }
        Ok(())
    }

    /// Complete the retained actor-style overlap pass and its required obstacle
    /// repeat. Tiny actor-pair contact ends the pass without the repeat, even
    /// after earlier separation. Other late response stages remain separate.
    pub fn resolve_ordinary_overlap_stage(
        &mut self,
        id: ScriptActorId,
        query: OrdinaryObstacleQuery<'_>,
        environment: ObstacleEnvironment,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let pass =
            self.resolve_ordinary_overlaps(id, query.scene, query.animations, query.prepared)?;
        if let super::overlap::OrdinaryOverlapPass::Landed {
            other,
            admitted: true,
        } = pass
        {
            self.request_landing_groups(id, other, &environment, sounds)?;
        }
        if matches!(
            pass,
            super::overlap::OrdinaryOverlapPass::Complete {
                needs_polygon_repair: true
            }
        ) {
            self.resolve_ordinary_obstacle_wrapper(id, query, environment, sounds)?;
        }
        Ok(())
    }

    /// The animation requests of an admitted actor landing: `anim_misc1` on the other actor, then
    /// the landing group on the actor: `anim_fight_land` holding a weapon, else `anim_land_torch` with a burning torch, else
    /// `anim_land`. Requests need the animation system and a prepared animation; otherwise they are
    /// skipped, as the original's request routine does.
    fn request_landing_groups(
        &mut self,
        id: ScriptActorId,
        other: ScriptActorId,
        environment: &ObstacleEnvironment,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        if !self.updates.animation_system {
            return Ok(());
        }
        if self.actors[other.index].animation.is_some() {
            self.request_ordinary_group(
                other,
                AnimationGroup::MISC1,
                false,
                environment.ticks,
                sounds,
            )?;
        }
        let actor = &self.actors[id.index];
        let control = actor
            .control
            .as_ref()
            .context("ordinary landing control unavailable")?;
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
            environment.item_system_ready,
            environment.shell_execution,
        );
        let landing = if holding {
            AnimationGroup::FIGHT_LAND
        } else if control.torch_burning != 0 {
            AnimationGroup::LAND_TORCH
        } else {
            AnimationGroup::FIRST_LAND_GROUP
        };
        if actor.animation.is_some() {
            self.request_ordinary_group(id, landing, false, environment.ticks, sounds)?;
        }
        Ok(())
    }

    /// Run the three original forward probes and their motion transitions using
    /// one retained candidate record. Selected-player auto-grab needs its own
    /// gameplay owner and remains explicitly unavailable when a responding hit
    /// reaches that service. Non-player actors use the full ordinary wrapper.
    pub fn resolve_ordinary_obstacle_wrapper(
        &mut self,
        id: ScriptActorId,
        query: OrdinaryObstacleQuery<'_>,
        environment: ObstacleEnvironment,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        self.require_collision_query(id, query.prepared, query.scene, query.animations)?;
        if let Some(player) = environment.selected_player {
            self.resolve(player)?;
        }
        let post_height = query.scene.settings.post_collide_height as i32;
        let offsets = [
            0,
            self.ordinary_collision_shape(id)?.positive_extent[1].wrapping_sub(post_height >> 2),
            self.ordinary_collision_shape(id)?.positive_extent[1].wrapping_sub(post_height),
        ];
        for (stage, offset) in offsets.into_iter().enumerate() {
            if stage == 1 {
                let control = self.actors[id.index]
                    .control
                    .as_ref()
                    .context("ordinary obstacle wrapper control unavailable")?;
                if control.queued_motion == JumpMotion::NONE
                    && control.falling_state == JumpMotion::NONE
                {
                    continue;
                }
            }
            if self.resolve_ordinary_forward_obstacle(
                id,
                OrdinaryObstacleQuery {
                    vertical_offset: offset,
                    respond: stage != 1,
                    ..query
                },
            )? {
                if stage != 1 {
                    self.actors[id.index]
                        .control
                        .as_mut()
                        .context("ordinary obstacle wrapper control unavailable")?
                        .last_collide |= crate::script::CollisionFlags::VALIDATE_FORWARD_FAILED;
                    ensure!(
                        !(environment.auto_grab && environment.selected_player == Some(id)),
                        "world {} instance {}: selected-player obstacle auto-grab service unavailable",
                        self.world,
                        id.index
                    );
                }
                self.apply_ordinary_obstacle_transition(id, query.animations, environment, sounds)?;
            }
        }
        Ok(())
    }
}
