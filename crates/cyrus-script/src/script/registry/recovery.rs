//! Ordinary collision rollback restores separately owned position and receiver state.
use super::{ScriptActorId, ScriptWorld};
use crate::script::JumpMotion;
use anyhow::{Context, Result, ensure};
use cyrus_assets::script::PlacementType;
use cyrus_soup::{AnimationGroup, Attribute};
use cyrus_world::heading::wrap;
use cyrus_world::{
    animation::ActorAnimationCheckpoint,
    sound::{AnimationSoundState, ScriptSound},
};

/// Post-advancement receiver and movement flags for one ordinary actor update.
/// Position comes from the update-entry or stable record at the owning response.
pub struct OrdinaryRollbackSnapshot {
    actor: ScriptActorId,
    move_counter: u8,
    pub(super) landing_recovery: bool,
    animation: Option<(ActorAnimationCheckpoint, Option<u32>)>,
}

/// Current geometry, fresh-admission view, and shared random owner for nonplayer recovery.
/// The candidate list is rebuilt from this view and actor order, independently of
/// the ordinary update's retained collision list.
pub struct OrdinaryStableRecoveryInputs<'a> {
    pub scene: &'a crate::player::data::PlayerScene,
    pub animations: &'a cyrus_assets::animation::Animations,
    pub view: [i32; 2],
    pub actors: &'a [ScriptActorId],
    pub random: &'a mut cyrus_game::random::EngineRandom,
}

impl ScriptWorld {
    /// Complete the admitted ordinary script wrapper's response-record maintenance.
    /// A nonzero record below age 200 requires caller-owned nominal ticks.
    /// The addition wraps as a byte; zero records reset age without reading timing.
    pub fn finish_ordinary_script_response(
        &mut self,
        id: ScriptActorId,
        nominal_ticks: Option<u32>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let control = self.actors[index].control.as_mut().with_context(|| {
            format!(
                "world {} instance {index}: ordinary script response control unavailable",
                self.world
            )
        })?;
        let marked = !control.last_collide.is_empty();
        if !marked {
            control.last_collide_count = 0;
        } else if control.last_collide_count < 200 {
            let ticks = nominal_ticks.with_context(|| {
                format!(
                    "world {} instance {index}: ordinary script response requires nominal_ticks",
                    self.world
                )
            })?;
            control.last_collide_count = control.last_collide_count.wrapping_add(ticks as u8);
        }
        control.last_collide = crate::script::CollisionFlags::default();
        control.overlap_contact_identifier = 0;
        Ok(())
    }

    /// Save after ordinary animation advancement and before movement/collision.
    /// The audio owner captures its remembered slot in the same command order.
    pub fn capture_ordinary_rollback(
        &self,
        id: ScriptActorId,
        sounds: &mut dyn FnMut(ScriptActorId, ScriptSound) -> Result<()>,
    ) -> Result<OrdinaryRollbackSnapshot> {
        let actor = &self.actors[self.resolve(id)?];
        let move_counter = actor
            .control
            .as_ref()
            .context("ordinary rollback control unavailable")?
            .move_counter;
        let animation = actor
            .animation
            .as_ref()
            .map(|animation| -> Result<_> {
                Ok((animation.playback.checkpoint()?, animation.frame))
            })
            .transpose()?;
        if animation.is_some() {
            sounds(
                id,
                ScriptSound::AnimationState(AnimationSoundState::Capture),
            )?;
        }
        Ok(OrdinaryRollbackSnapshot {
            actor: id,
            landing_recovery: actor.animation.as_ref().is_some_and(|animation| {
                matches!(
                    animation.playback.current_group(),
                    Some(
                        AnimationGroup::LAND_RUN
                            | AnimationGroup::LAND_RIGHT_TORCH
                            | AnimationGroup::LAND_LEFT
                            | AnimationGroup::LAND_LEFT_TORCH
                            | AnimationGroup::FIGHT_LAND_RIGHT
                            | AnimationGroup::FIGHT_LAND_LEFT
                    )
                )
            }),
            move_counter,
            animation,
        })
    }

    /// Apply the ordinary nonplayer stable response, including remembered-sound
    /// rollback, shared heading draw, and the age-gated bounds probe.
    /// Returns whether rejection changed the actor. Invalid stable records and
    /// accepted probes do not consume random state or restore the snapshot.
    pub fn recover_ordinary_stable(
        &mut self,
        id: ScriptActorId,
        input: OrdinaryStableRecoveryInputs<'_>,
        snapshot: &OrdinaryRollbackSnapshot,
        sounds: &mut dyn FnMut(ScriptActorId, ScriptSound) -> Result<()>,
    ) -> Result<bool> {
        let index = self.resolve(id)?;
        ensure!(
            snapshot.actor == id,
            "ordinary stable recovery snapshot belongs to another actor"
        );
        let control = self.actors[index]
            .control
            .as_ref()
            .context("ordinary stable recovery control unavailable")?;
        if !control.stable_position_valid {
            return Ok(false);
        }
        let position = control.stable_local_position;
        let age = control.last_collide_count;
        let prepared = self.prepare_stable_recovery_query(
            id,
            input.scene,
            input.animations,
            input.view,
            input.actors,
        )?;
        if self.query_stable_recovery(id, &prepared, input.scene, input.animations)? {
            return Ok(false);
        }
        // A rejected probe takes objects through a separate path.
        ensure!(
            self.actors[index]
                .placement()
                .is_some_and(|placement| placement.object_type == PlacementType::MODEL),
            "world {} instance {index}: stable recovery of an object is unavailable",
            self.world
        );
        let turn = i32::from(self.actors[index].attributes[Attribute::TurnSpeed]);
        ensure!(
            turn != 0,
            "world {} instance {index}: ordinary stable recovery attr_turn_speed must admit a positive random bound",
            self.world
        );
        self.restore_ordinary_rollback(id, snapshot, sounds)?;
        let actor = &mut self.actors[index];
        actor.attributes[Attribute::Weight] = 0;
        let control = actor
            .control
            .as_mut()
            .expect("validated stable recovery control");
        control.falling_state = JumpMotion::NONE;
        control.slide_flag = 0;
        control.last_collide |= crate::script::CollisionFlags::ROLLBACK;
        let heading_delta = input.random.rnd(turn * 4)? - turn * 2;
        let spatial = self
            .spatial
            .as_mut()
            .context("ordinary stable recovery spatial state unavailable")?
            .actor_mut(index)?;
        spatial.local.position = position;
        spatial.local.angles[1] = wrap(spatial.local.angles[1].wrapping_add(heading_delta));
        if age > 16 {
            self.resolve_ordinary_bounds_obstacle(
                id,
                super::obstacle::OrdinaryObstacleQuery {
                    scene: input.scene,
                    animations: input.animations,
                    prepared: &prepared.prepared,
                    vertical_offset: 0,
                    respond: true,
                },
            )?;
        }
        Ok(true)
    }

    /// The first half of the selected player's stable recovery: when its stable record is valid
    /// and the probe rejects, restore the stable position, clear `attr_weight`, falling and sliding,
    /// restore the movement flags and animation snapshot and mark collision transition bit 1.
    /// Returns the attempted position and the falling byte before recovery for the caller's
    /// follow-up ground response; `None` when no recovery happened.
    pub(super) fn begin_selected_stable_recovery(
        &mut self,
        id: ScriptActorId,
        input: &OrdinaryStableRecoveryInputs<'_>,
        snapshot: &OrdinaryRollbackSnapshot,
        sounds: &mut dyn FnMut(ScriptActorId, ScriptSound) -> Result<()>,
    ) -> Result<Option<([i32; 3], JumpMotion)>> {
        let index = self.resolve(id)?;
        let control = self.actors[index]
            .control
            .as_ref()
            .context("selected stable recovery control unavailable")?;
        if !control.stable_position_valid {
            return Ok(None);
        }
        let stable = control.stable_local_position;
        let falling = control.falling_state;
        let prepared = self.prepare_stable_recovery_query(
            id,
            input.scene,
            input.animations,
            input.view,
            input.actors,
        )?;
        if self.query_stable_recovery(id, &prepared, input.scene, input.animations)? {
            return Ok(None);
        }
        let attempted = self.spatial(id)?.local.position;
        self.restore_ordinary_rollback(id, snapshot, sounds)?;
        let actor = &mut self.actors[index];
        actor.attributes[Attribute::Weight] = 0;
        let control = actor
            .control
            .as_mut()
            .expect("validated stable recovery control");
        control.falling_state = JumpMotion::NONE;
        control.slide_flag = 0;
        control.last_collide |= crate::script::CollisionFlags::ROLLBACK;
        self.spatial
            .as_mut()
            .context("selected stable recovery spatial state unavailable")?
            .actor_mut(index)?
            .local
            .position = stable;
        Ok(Some((attempted, falling)))
    }

    /// The second half of the selected player's stable recovery, when the follow-up ground
    /// response found no support: the attempted position returns, the stable record becomes
    /// invalid and the falling byte comes back.
    pub(super) fn undo_selected_stable_recovery(
        &mut self,
        id: ScriptActorId,
        attempted: [i32; 3],
        falling: JumpMotion,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        self.spatial
            .as_mut()
            .context("selected stable recovery spatial state unavailable")?
            .actor_mut(index)?
            .local
            .position = attempted;
        let control = self.actors[index]
            .control
            .as_mut()
            .context("selected stable recovery control unavailable")?;
        control.stable_position_valid = false;
        control.falling_state = falling;
        Ok(())
    }

    pub(super) fn restore_ordinary_rollback(
        &mut self,
        id: ScriptActorId,
        snapshot: &OrdinaryRollbackSnapshot,
        sounds: &mut dyn FnMut(ScriptActorId, ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        ensure!(
            snapshot.actor == id,
            "world {} instance {index}: rollback snapshot belongs to another actor or generation",
            self.world
        );
        self.transient.rolled_back = true;
        let actor = &mut self.actors[index];
        ensure!(
            actor.animation.is_some() == snapshot.animation.is_some(),
            "world {} instance {index}: rollback animation receiver changed",
            self.world
        );
        if let Some((playback, frame)) = &snapshot.animation {
            let animation = actor
                .animation
                .as_mut()
                .expect("validated rollback receiver");
            animation.playback.restore_checkpoint(playback)?;
            animation.frame = *frame;
            sounds(
                id,
                ScriptSound::AnimationState(AnimationSoundState::Restore),
            )?;
        }
        actor
            .control
            .as_mut()
            .context("ordinary rollback control unavailable")?
            .move_counter = snapshot.move_counter;
        Ok(())
    }

    /// Retain the ordinary end-of-update water-veto position when dry or falling.
    /// Water without falling preserves the earlier record, independently of
    /// update-entry and stable-position snapshots.
    pub fn retain_ordinary_water_position(&mut self, id: ScriptActorId) -> Result<bool> {
        let index = self.resolve(id)?;
        let falling = self.actors[index]
            .control
            .as_ref()
            .context("ordinary water position control unavailable")?
            .falling_state
            != JumpMotion::NONE;
        if self.actor_surface(id)?.is_water() && !falling {
            return Ok(false);
        }
        let position = self.spatial(id)?.local.position;
        self.spatial
            .as_mut()
            .context("ordinary water position spatial state unavailable")?
            .actor_mut(index)?
            .water_rollback_position = Some(position);
        Ok(true)
    }

    /// Apply the ordinary nonplayer water veto. Returns the original changed
    /// flag for the caller's remaining update stages. Selected players and actors
    /// with falling or queued motion return before reading surface state.
    pub fn rollback_ordinary_water(
        &mut self,
        id: ScriptActorId,
        selected_player: Option<ScriptActorId>,
        snapshot: &OrdinaryRollbackSnapshot,
        sounds: &mut dyn FnMut(ScriptActorId, ScriptSound) -> Result<()>,
    ) -> Result<bool> {
        let index = self.resolve(id)?;
        if Some(id) == selected_player {
            return Ok(false);
        }
        let control = self.actors[index]
            .control
            .as_ref()
            .context("ordinary water rollback control unavailable")?;
        if control.falling_state != JumpMotion::NONE || control.queued_motion != JumpMotion::NONE {
            return Ok(false);
        }
        if !self.actor_surface(id)?.is_water() {
            return Ok(false);
        }
        let position = self
            .spatial(id)?
            .water_rollback_position
            .context("ordinary water rollback retained position unavailable")?;
        self.restore_ordinary_rollback(id, snapshot, sounds)?;
        self.spatial
            .as_mut()
            .context("ordinary water rollback spatial state unavailable")?
            .actor_mut(index)?
            .local
            .position = position;
        let actor = &mut self.actors[index];
        actor.attributes[Attribute::Weight] = 0;
        actor
            .control
            .as_mut()
            .expect("validated water rollback control")
            .last_collide |= crate::script::CollisionFlags::ROLLBACK;
        Ok(true)
    }
}
