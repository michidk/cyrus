//! Animation binding and initialization of map and player actors.
use super::*;

impl ScriptWorld {
    /// Prepares one actor's animation without granting update eligibility.
    /// The default group is supplied by an established caller, not inferred from placement.
    pub fn bind_animation(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        default: AnimationGroup,
    ) -> Result<()> {
        let index = self.validate_animation_binding(id, data)?;
        let playback = cyrus_world::animation::ActorAnimation::from_asset(
            data,
            self.actors[index].name(),
            default,
        )?;
        self.actors[index].animation = Some(ScriptAnimation {
            playback,
            frame: None,
        });
        Ok(())
    }

    /// Initialize an ordinary placed animation-table model using shared nominal ticks.
    /// This does not grant update eligibility or initialize standalone player roles.
    /// Actor events execute against this world's camera/effect owners at their command;
    /// the callback receives sounds and transitions. Failures are sticky because
    /// already-dispatched effects cannot be rolled back.
    pub fn initialize_map_animation(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.validate_animation_binding(id, data)?;
        let position = animation_sound_position(self.spatial.as_ref(), index);
        let contact_profile = if self.actors[index].attributes[Attribute::Combat] != 0 {
            data.combat_contact_profile(self.actors[index].name())?
        } else {
            Default::default()
        };
        let events = effects::ActorEventContext::capture(self, id);
        let camera = &mut self.camera.state;
        let effects = &mut self.effects;
        let actor = &mut self.actors[index];
        let placement = actor
            .placement()
            .context("animation initialization requires a map actor")?;
        anyhow::ensure!(
            placement.object_type == PlacementType::MODEL,
            "world {} instance {index}: animation initialization requires map object type 1",
            self.world
        );
        anyhow::ensure!(
            data.actor(actor.name())?["model_load_path"].as_str() == Some("animation_table"),
            "world {} instance {index}: actor does not use an animation model table",
            self.world
        );
        // With the animation system off the request routine returns before touching the record,
        // so the two initial panic requests leave it with no current or pending group and no frame.
        let result = if self.updates.animation_system {
            cyrus_world::animation::ActorAnimation::initialize(
                data,
                actor.name(),
                ticks,
                &mut |sound| {
                    if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                        return events.dispatch(flags, camera.as_mut(), effects);
                    }
                    sounds(
                        id,
                        super::super::ScriptSound::Animation {
                            sound,
                            surface: actor.surface,
                            position,
                        },
                    )
                },
            )
        } else {
            cyrus_world::animation::ActorAnimation::from_asset(
                data,
                actor.name(),
                AnimationGroup::PANIC,
            )
            .map(|playback| (playback, None))
        };
        match result {
            Ok((playback, frame)) => {
                actor
                    .control
                    .as_mut()
                    .expect("type-one map actor has allocation state")
                    .combat_death_default = (actor.attributes[Attribute::Combat] != 0).then_some(0);
                let control = actor.control.as_mut().expect("allocated map control");
                control.combat = super::super::CombatControlState::initialize(
                    &actor.attributes,
                    control.combat.as_ref(),
                    &mut self.next_combat_index,
                    &self.combat.attacks,
                    contact_profile,
                )
                .with_context(|| {
                    format!("world {} instance {index} combat construction", self.world)
                })?;
                actor.animation = Some(ScriptAnimation { playback, frame });
                Ok(())
            }
            Err(error) => {
                let message = format!(
                    "world {} instance {index} animation initialization: {error:#}",
                    self.world
                );
                actor.animation_failure = Some(message.clone());
                anyhow::bail!(message)
            }
        }
    }

    /// Select a nonplayer map actor's ordinary default using its owned state.
    /// Item readiness and shared nominal ticks come from the invoking game stage.
    /// This is separate from advancement and never grants update eligibility.
    pub fn select_map_animation_default(
        &mut self,
        id: ScriptActorId,
        item_system_ready: bool,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let selected = self.selected_player_index() == Some(index);
        // The selected player's deep-water default also runs the weapon cleanup first.
        if selected
            && self.actors[index].failure().is_none()
            && self.actors[index]
                .control
                .as_ref()
                .is_some_and(|control| control.ai_type != AiType::DEAD)
            && self.actors[index]
                .surface
                .is_some_and(Surface::is_deep_water)
        {
            self.cleanup_actor_weapon(id, id, ticks, sounds)?;
        }
        let events = effects::ActorEventContext::capture(self, id);
        let camera = &mut self.camera.state;
        let effects = &mut self.effects;
        let actor = &mut self.actors[index];
        if let Some(error) = actor.failure() {
            anyhow::bail!("{error}");
        }
        let control = actor.control.as_ref().with_context(|| {
            format!(
                "world {} instance {index}: ordinary map control state unavailable",
                self.world
            )
        })?;
        let animation = actor.animation.as_mut().with_context(|| {
            format!(
                "world {} instance {index}: animation not prepared",
                self.world
            )
        })?;
        let group = if control.ai_type == AiType::DEAD {
            if let Some(default) = control.combat_death_default {
                AnimationGroup::from_index(default as u16)
            } else if animation
                .playback
                .has_group(AnimationGroup::DEATH_FIGHT_STAB_END)
            {
                AnimationGroup::DEATH_FIGHT_STAB_END
            } else {
                AnimationGroup::DEATH_FIGHT_HARD_END
            }
        } else if selected && actor.surface.is_some_and(Surface::is_deep_water) {
            // The selected player in deep water treads water after the weapon cleanup above.
            AnimationGroup::SWIM_IDLE
        } else if control.rope_attached {
            AnimationGroup::ROPE_PANIC
        } else if control.living_state == LivingState::HANGING {
            AnimationGroup::IDLE_LEDGE
        } else {
            let (holding, drawing, sheathing) = super::super::activation::weapon_predicates(
                control.living_state,
                Some(super::super::ActivationAnimation {
                    group: animation.playback.current_group(),
                }),
                control.combat_death_default.is_some(),
                control.weapon_drawn,
                actor.attributes[Attribute::HoldingWeapon],
                item_system_ready,
                false,
            );
            if sheathing {
                AnimationGroup::from_index(actor.attributes[Attribute::PanicGroup].into())
            } else if drawing || holding {
                AnimationGroup::FIGHT_PANIC
            } else if control.torch_burning != 0 {
                AnimationGroup::IDLE_TORCH
            } else {
                AnimationGroup::from_index(actor.attributes[Attribute::PanicGroup].into())
            }
        };
        let position = animation_sound_position(self.spatial.as_ref(), index);
        let surface = actor.surface;
        let result = animation
            .playback
            .select_default_with_sounds(group, ticks, &mut |sound| {
                if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                    return events.dispatch(flags, camera.as_mut(), effects);
                }
                sounds(
                    id,
                    super::super::ScriptSound::Animation {
                        sound,
                        surface,
                        position,
                    },
                )
            });
        match result {
            Ok(frame) => {
                animation.frame = frame.or(animation.frame);
                Ok(())
            }
            Err(error) => {
                let message = format!(
                    "world {} instance {index} default selection: {error:#}",
                    self.world
                );
                actor.animation_failure = Some(message.clone());
                anyhow::bail!(message)
            }
        }
    }

    pub(super) fn validate_animation_binding(
        &self,
        id: ScriptActorId,
        data: &Animations,
    ) -> Result<usize> {
        let index = self.resolve(id)?;
        anyhow::ensure!(
            data.world == self.world,
            "world {} animation data belongs to world {}",
            self.world,
            data.world
        );
        anyhow::ensure!(
            data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} animation/script cache generation mismatch; re-export the world",
            self.world
        );
        let actor = &self.actors[index];
        if let Some(error) = actor.failure() {
            anyhow::bail!("{error}");
        }
        anyhow::ensure!(
            actor.animation.is_none(),
            "world {} instance {index}: animation already prepared",
            self.world
        );
        Ok(index)
    }
    /// Construct a standalone player role's animation and combat association once.
    /// The caller owns entry position/surface snapshots for synchronous sounds and
    /// supplies the existing nominal ticks. Actor events execute against this world's
    /// current logical pose and camera/effect owners. This does not advance controls.
    pub fn initialize_player_animation(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        ticks: u32,
        sounds: &mut dyn FnMut(cyrus_world::animation::AnimationSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.validate_animation_binding(id, data)?;
        let contact_profile = if self.actors[index].attributes[Attribute::Combat] != 0 {
            data.combat_contact_profile(self.actors[index].name())?
        } else {
            Default::default()
        };
        let events = effects::ActorEventContext::capture(self, id);
        let camera = &mut self.camera.state;
        let effects = &mut self.effects;
        let actor = &mut self.actors[index];
        anyhow::ensure!(
            matches!(
                actor.source,
                ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
            ),
            "world {} instance {index}: player initialization requires a standalone player role",
            self.world
        );
        let control = actor
            .control
            .as_mut()
            .expect("player role has allocation state");
        self.globals.initialize_player_controller();
        if matches!(actor.source, ScriptActorSource::Player) {
            let captured = self
                .globals
                .selected_health
                .as_ref()
                .and_then(|health| health.death())
                .and_then(|death| death.local_position());
            let mut health =
                super::super::SelectedHealthState::initialized(actor.attributes[Attribute::Health]);
            health.retain_death_position(captured);
            self.globals.selected_health = Some(health);
        }
        control.combat_death_default = (actor.attributes[Attribute::Combat] != 0).then_some(0);
        control.combat = super::super::CombatControlState::initialize(
            &actor.attributes,
            control.combat.as_ref(),
            &mut self.next_combat_index,
            &self.combat.attacks,
            contact_profile,
        )
        .with_context(|| {
            format!(
                "world {} instance {index} player combat construction",
                self.world
            )
        })?;
        let mut emit = |sound| {
            if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                return events.dispatch(flags, camera.as_mut(), effects);
            }
            sounds(sound)
        };
        let result = if self.updates.animation_system {
            crate::player::placement::initial_role_animation(data, actor.name(), ticks, &mut emit)
        } else {
            cyrus_world::animation::ActorAnimation::from_asset(
                data,
                actor.name(),
                AnimationGroup::PANIC,
            )
            .map(|playback| (playback, None))
        };
        match result {
            Ok((playback, frame)) => {
                actor.animation = Some(ScriptAnimation { playback, frame });
                if matches!(actor.source, ScriptActorSource::AlternatePlayer) {
                    actor
                        .control
                        .as_mut()
                        .expect("player role has allocation state")
                        .hidden = true;
                }
                Ok(())
            }
            Err(error) => {
                let message = format!(
                    "world {} instance {index} player initialization: {error:#}",
                    self.world
                );
                actor.animation_failure = Some(message.clone());
                anyhow::bail!(message)
            }
        }
    }

    /// The admitted player stage and SOUP share this playback and selected file frame.
    pub(crate) fn player_animation(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        ticks: u32,
        sounds: &mut dyn FnMut(cyrus_world::animation::AnimationSound) -> Result<()>,
    ) -> Result<&mut ScriptAnimation> {
        let index = self.resolve(id)?;
        anyhow::ensure!(
            self.selected_player_index() == Some(index),
            "world {} instance {index}: grounded update requires the logical player",
            self.world
        );
        anyhow::ensure!(
            data.world == self.world
                && data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} player animation/script cache generation mismatch; re-export the world",
            self.world
        );
        if let Some(error) = self.actors[index].failure() {
            anyhow::bail!("world {} player: {error}", self.world);
        }
        if self.actors[index].animation.is_none() {
            self.initialize_player_animation(id, data, ticks, sounds)?;
        }
        Ok(self.actors[index]
            .animation
            .as_mut()
            .expect("player animation initialized"))
    }

    /// Last selected file frame; resolve through this world's animation asset for presentation.
    pub fn animation_frame(&self, id: ScriptActorId) -> Result<Option<u32>> {
        let index = self.resolve(id)?;
        Ok(self.actors[index]
            .animation
            .as_ref()
            .and_then(|animation| animation.frame))
    }
}
