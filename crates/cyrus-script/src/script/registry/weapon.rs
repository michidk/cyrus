//! Authoritative combat entry and weapon transitions follow preservation's engine/animation.md.
use super::{ScriptActorId, ScriptWorld};
use crate::script::AiType;
use crate::script::CombatFlags;
use crate::script::JumpMotion;
use crate::script::LivingState;
use crate::script::ScriptControl;
use anyhow::{Context, Result};
use cyrus_assets::script::TauntType;
use cyrus_assets::surface::Surface;
use cyrus_soup::{AnimationGroup, Attribute};

/// Shared engine gates for a caller-admitted weapon operation.
/// Selected identity is validated against the current logical generation.
#[derive(Clone, Copy, Debug)]
pub struct WeaponInputs {
    pub selected_player: ScriptActorId,
    pub item_system_ready: bool,
    pub shell_execution: bool,
}

/// Timing and presentation gates supplied by the owning combat invocation.
#[derive(Clone, Copy, Debug)]
pub struct CombatEntryInputs {
    pub weapon: WeaponInputs,
    pub nominal_ticks: u32,
    pub taunt_animation_admitted: bool,
    /// Global IsDead override for the selected actor, independent of lifecycle state.
    pub selected_player_death_override: bool,
}

impl super::ScriptActor {
    pub(super) fn hand_item(
        &mut self,
        item: i32,
        hud: &crate::script::ScriptHud,
        shell_execution: Option<bool>,
    ) -> Result<()> {
        let surface = self
            .surface
            .context("HandItem receiver surface unavailable")?;
        let control = self
            .control
            .as_mut()
            .context("HandItem receiver control unavailable")?;
        if surface.is_deep_water()
            || control.living_state.is_ledge()
            || control.living_state.is_actor_bounce()
            || control.falling_state != JumpMotion::NONE
            || control.slide_flag != 0
            || control.queued_motion != JumpMotion::NONE
            || self.attributes[Attribute::HoldingWeapon] != 0
        {
            return Ok(());
        }
        let shell = shell_execution.context("HandItem shell admission unavailable")?;
        if shell
            || super::super::activation::weapon_predicates(
                control.living_state,
                self.animation
                    .as_ref()
                    .map(|animation| crate::script::ActivationAnimation {
                        group: animation.playback.current_group(),
                    }),
                control.combat_death_default.is_some(),
                control.weapon_drawn,
                self.attributes[Attribute::HoldingWeapon],
                true,
                shell,
            )
            .0
        {
            return Ok(());
        }
        let item = u16::try_from(item).context("HandItem item ID outside u16 range")?;
        hud.validate_item(item)?;
        control.held_item = Some(item as u8);
        Ok(())
    }
}

/// A synchronous borrow of one authoritative logical actor and its shared globals.
pub(super) struct CombatReceiver<'a> {
    actor: &'a mut super::ScriptActor,
    globals: &'a mut crate::script::GameplayGlobals,
    world: u32,
    id: ScriptActorId,
    position: Option<[i32; 3]>,
    events: Option<super::effects::ActorEventDispatch<'a>>,
}
impl<'a> CombatReceiver<'a> {
    pub(super) fn new(
        actor: &'a mut super::ScriptActor,
        globals: &'a mut crate::script::GameplayGlobals,
        world: u32,
        id: ScriptActorId,
        position: Option<[i32; 3]>,
    ) -> Result<Self> {
        if let Some(error) = actor.failure() {
            anyhow::bail!("{error}");
        }
        Ok(Self {
            actor,
            globals,
            world,
            id,
            position,
            events: None,
        })
    }
    pub(super) fn with_events(mut self, events: super::effects::ActorEventDispatch<'a>) -> Self {
        self.events = Some(events);
        self
    }
    /// An actor that always holds its weapon (`attr_holding_weapon`) keeps it drawn while `attr_weapon`
    /// names a weapon item, and drawing or sheathing never runs; without such an item the
    /// holding attributes are cleared. Without combat state the weapon is not drawn.
    fn hold_intrinsic_weapon(&mut self, hud: &crate::script::ScriptHud) {
        let actor = &mut *self.actor;
        let weapon = actor.attributes[Attribute::Weapon];
        let valid = weapon != 0 && hud.validate_weapon(weapon).is_ok();
        if !valid {
            actor.attributes[Attribute::HoldingWeapon] = 0;
            actor.attributes[Attribute::Weapon] = 0;
        }
        let control = actor
            .control
            .as_mut()
            .expect("validated weapon transition control");
        control.weapon_drawn = valid && control.combat.is_some();
        if valid
            && matches!(
                control.living_state,
                LivingState::DRAWING_SWORD | LivingState::SHEATHING_SWORD
            )
        {
            control.living_state = LivingState::ORDINARY;
        }
    }

    fn update_weapon_transition(
        &mut self,
        inputs: WeaponInputs,
        hud: &crate::script::ScriptHud,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let actor = &*self.actor;
        if !inputs.item_system_ready || inputs.shell_execution || actor.animation.is_none() {
            return Ok(());
        }
        let control = actor
            .control
            .as_ref()
            .context("weapon transition control unavailable")?;
        if control.combat.is_none() && actor.attributes[Attribute::HoldingWeapon] == 0 {
            return Ok(());
        }
        if actor.attributes[Attribute::HoldingWeapon] != 0 {
            self.hold_intrinsic_weapon(hud);
        }
        let actor = &*self.actor;
        let control = actor.control.as_ref().expect("validated weapon control");
        let weapon = actor.attributes[Attribute::Weapon];
        hud.validate_weapon(weapon)?;
        let state = control.living_state;
        let requested = match state {
            LivingState::DRAWING_SWORD => Some(AnimationGroup::DRAW_SWORD),
            LivingState::SHEATHING_SWORD
                if actor
                    .animation
                    .as_ref()
                    .and_then(|animation| animation.playback.current_group())
                    != Some(AnimationGroup::SHEATH_SWORD) =>
            {
                Some(AnimationGroup::SHEATH_SWORD)
            }
            _ => None,
        };
        let position = self.position;
        let actor = &mut *self.actor;
        let surface = actor.surface;
        let animation = actor
            .animation
            .as_mut()
            .expect("validated weapon animation");
        if let Some(group) = requested {
            let frame =
                animation
                    .playback
                    .request_with_sounds(group, 0, nominal_ticks, &mut |sound| {
                        if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                            return self
                                .events
                                .as_mut()
                                .context("combat actor-event services unavailable")?
                                .dispatch(flags);
                        }
                        sounds(
                            self.id,
                            crate::script::ScriptSound::Animation {
                                sound,
                                surface,
                                position,
                            },
                        )
                    })?;
            animation.frame = frame.or(animation.frame);
            // A newly requested sheath group is tested on the next admitted pass.
            if state == LivingState::SHEATHING_SWORD {
                return Ok(());
            }
        }
        let (group, pending, progress) = animation.playback.frame_wait_state()?;
        let control = actor.control.as_mut().expect("validated weapon control");
        if state == LivingState::DRAWING_SWORD
            && group == i32::from(AnimationGroup::DRAW_SWORD)
            && progress >= actor.attributes[Attribute::DrawFrame]
        {
            control.weapon_drawn = true;
            control.living_state = LivingState::ORDINARY;
        } else if state == LivingState::SHEATHING_SWORD
            && group == i32::from(AnimationGroup::SHEATH_SWORD)
            && progress >= actor.attributes[Attribute::SheathFrame]
        {
            control.weapon_drawn = false;
            control.living_state = LivingState::ORDINARY;
            if pending == 129 {
                animation
                    .playback
                    .cancel_pending_group(AnimationGroup::SHEATH_SWORD)?;
            }
        }
        Ok(())
    }

    fn cleanup(
        &mut self,
        selected_player: ScriptActorId,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.id.index;

        let actor = &mut *self.actor;
        let control = actor
            .control
            .as_mut()
            .context("weapon control unavailable")?;
        if control.weapon_drawn {
            anyhow::ensure!(
                control.combat.is_some(),
                "drawn weapon combat state unavailable"
            );
        }
        if self.id == selected_player
            && let Some(animation) = actor.animation.as_mut().filter(|animation| {
                matches!(
                    animation.playback.current_group(),
                    Some(AnimationGroup::DRAW_SWORD | AnimationGroup::SHEATH_SWORD)
                )
            })
        {
            let position = self.position;
            let surface = actor.surface;
            let default = animation.playback.default_group();
            let result = animation.playback.force_request_with_sounds(
                default,
                0,
                nominal_ticks,
                &mut |sound| {
                    if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                        return self
                            .events
                            .as_mut()
                            .context("combat actor-event services unavailable")?
                            .dispatch(flags);
                    }
                    sounds(
                        self.id,
                        crate::script::ScriptSound::Animation {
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
                        "world {} instance {index} weapon cleanup animation: {error:#}",
                        self.world
                    );
                    actor.animation_failure = Some(message.clone());
                    anyhow::bail!(message);
                }
            }
        }
        if matches!(
            control.living_state,
            LivingState::DRAWING_SWORD | LivingState::SHEATHING_SWORD
        ) {
            control.living_state = LivingState::ORDINARY;
            control.extra_time = 0;
        }
        if control.weapon_drawn {
            control.weapon_drawn = false;
            if self.id == selected_player {
                self.globals.request_candle_show();
            }
            control
                .combat
                .as_mut()
                .expect("validated drawn weapon combat")
                .flags
                .remove(CombatFlags::STANCE);
        }
        Ok(())
    }
    fn draw(
        &mut self,
        inputs: WeaponInputs,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let actor = &*self.actor;
        let control = actor
            .control
            .as_ref()
            .context("weapon draw control unavailable")?;
        let animation = actor.animation.as_ref();
        let (holding, drawing, sheathing) = crate::script::activation::weapon_predicates(
            control.living_state,
            animation.map(|animation| crate::script::ActivationAnimation {
                group: animation.playback.current_group(),
            }),
            control.combat.is_some(),
            control.weapon_drawn,
            actor.attributes[Attribute::HoldingWeapon],
            inputs.item_system_ready,
            inputs.shell_execution,
        );
        if (self.id == inputs.selected_player && actor.attributes[Attribute::PlayerType] == 1)
            || !inputs.item_system_ready
            || animation.is_none()
            || inputs.shell_execution
            || control.rope_attached
            || control.living_state.is_bounce()
            || drawing
            || sheathing
            || holding
            || control.falling_state != JumpMotion::NONE
            || control.queued_motion != JumpMotion::NONE
            || control.living_state == LivingState::HANGING
        {
            return Ok(());
        }
        if control.held_item.is_some_and(|item| item != 0) || control.combat.is_none() {
            return self.cleanup(inputs.selected_player, nominal_ticks, sounds);
        }
        if control.living_state.is_ledge()
            || matches!(
                actor.surface.context("weapon draw surface unavailable")?,
                Surface::DEEPWATER | Surface::SCAPEDEEPWATER
            )
        {
            return Ok(());
        }
        let control = self
            .actor
            .control
            .as_mut()
            .expect("admitted weapon control");
        control.living_state = LivingState::DRAWING_SWORD;
        if self.id == inputs.selected_player {
            control
                .combat
                .as_mut()
                .expect("admitted assigned weapon")
                .flags
                .insert(CombatFlags::STANCE);
        }
        Ok(())
    }
    pub(super) fn begin(
        &mut self,
        inputs: CombatEntryInputs,
        random: Option<&mut cyrus_game::random::EngineRandom>,
        source: Option<&dyn crate::script::CombatTauntSource>,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let control = self
            .actor
            .control
            .as_mut()
            .context("combat entry control unavailable")?;
        if self.id != inputs.weapon.selected_player {
            control.script_control.insert(ScriptControl::HOOK_DISABLED);
        }
        if control.ai_type == AiType::COMBAT {
            return Ok(());
        }
        control.ai_type = AiType::COMBAT;
        if self.actor.attributes[Attribute::Weapon] != 0 {
            if self
                .actor
                .animation
                .as_ref()
                .is_some_and(|animation| animation.playback.has_group(AnimationGroup::DRAW_SWORD))
            {
                if !self
                    .actor
                    .control
                    .as_ref()
                    .expect("combat control")
                    .weapon_drawn
                {
                    self.draw(inputs.weapon, inputs.nominal_ticks, sounds)?;
                    let position = self.position;
                    let actor = &mut *self.actor;
                    let surface = actor.surface;
                    let animation = actor.animation.as_mut().expect("draw-sword animation");
                    let frame = animation
                        .playback
                        .force_request_with_sounds(
                            AnimationGroup::DRAW_SWORD,
                            0,
                            inputs.nominal_ticks,
                            &mut |sound| {
                                if let cyrus_world::animation::AnimationSound::Event { flags } =
                                    sound
                                {
                                    return self
                                        .events
                                        .as_mut()
                                        .context("combat actor-event services unavailable")?
                                        .dispatch(flags);
                                }
                                sounds(
                                    self.id,
                                    crate::script::ScriptSound::Animation {
                                        sound,
                                        surface,
                                        position,
                                    },
                                )
                            },
                        )
                        .map_err(|error| {
                            let message = format!(
                                "world {} instance {} combat entry animation: {error:#}",
                                self.world, self.id.index
                            );
                            actor.animation_failure = Some(message.clone());
                            anyhow::anyhow!(message)
                        })?;
                    animation.frame = frame.or(animation.frame);
                }
            } else {
                self.cleanup(inputs.weapon.selected_player, inputs.nominal_ticks, sounds)?;
                let control = self.actor.control.as_mut().expect("combat control");
                control.weapon_drawn = true;
                control.living_state = LivingState::ORDINARY;
            }
        } else {
            let control = self.actor.control.as_mut().expect("combat control");
            control.weapon_drawn = true;
            control.living_state = LivingState::ORDINARY;
        }
        self.actor
            .control
            .as_mut()
            .expect("combat control")
            .combat
            .as_mut()
            .context("combat entry assigned state unavailable")?
            .flags
            .insert(CombatFlags::STANCE);
        if !(self.id == inputs.weapon.selected_player && inputs.selected_player_death_override)
            && self
                .actor
                .combat_taunts
                .iter()
                .any(|taunt| taunt.trigger == TauntType::BEGIN_COMBAT && taunt.label != [0; 4])
        {
            let random = random.context("combat entry shared RNG unavailable")?;
            if let Some(taunt) =
                super::select_combat_taunt(self.actor, TauntType::BEGIN_COMBAT, random).cloned()
            {
                source
                    .context("combat entry prepared taunt source unavailable")?
                    .with_playback(&mut |playback| {
                        let events = &mut self.events;
                        let mut emit = |actor, sound| {
                            if let crate::script::ScriptSound::Animation {
                                sound: cyrus_world::animation::AnimationSound::Event { flags },
                                ..
                            } = sound
                            {
                                return events
                                    .as_mut()
                                    .context("combat taunt actor-event services unavailable")?
                                    .dispatch(flags);
                            }
                            sounds(actor, sound)
                        };
                        super::dialogue::present_taunt(
                            self.actor,
                            self.globals,
                            self.world,
                            self.id,
                            self.position,
                            &taunt,
                            playback,
                            inputs.nominal_ticks,
                            inputs.taunt_animation_admitted,
                            &mut emit,
                        )
                        .map(|_| ())
                    })?;
            }
        }

        Ok(())
    }
}

impl ScriptWorld {
    fn combat_receiver(
        &mut self,
        id: ScriptActorId,
        player: ScriptActorId,
    ) -> Result<CombatReceiver<'_>> {
        let index = self.resolve(id)?;
        self.resolve(player)?;
        let position = super::animation_sound_position(self.spatial.as_ref(), index);
        let events = super::effects::ActorEventDispatch {
            context: super::effects::ActorEventContext::capture(self, id),
            camera: self.camera.state.as_mut(),
            effects: &mut self.effects,
        };
        CombatReceiver::new(
            &mut self.actors[index],
            &mut self.globals,
            self.world,
            id,
            position,
        )
        .map(|receiver| receiver.with_events(events))
    }

    /// Validate the selected player's assigned item against current shared ownership.
    /// Called before ordinary traversal by an owner with established player state.
    /// Closed inventory leaves the actor untouched; a failed validity check clears
    /// the weapon attribute and applies the shared cleanup, without item acquisition.
    pub fn check_player_weapon(
        &mut self,
        selected_player: ScriptActorId,
        hud: &crate::script::ScriptHud,
        shell_execution: bool,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        if !hud.inventory_ready()? {
            return Ok(());
        }
        let index = self.resolve(selected_player)?;
        let actor = &self.actors[index];
        let weapon = actor.attributes[Attribute::Weapon];
        if actor.animation.is_none()
            || shell_execution
            || weapon == 0
            || !hud.owned_weapon(weapon)?
        {
            self.actors[index].attributes[Attribute::Weapon] = 0;
            self.actors[index].model.weapon = None;
            self.cleanup_actor_weapon(selected_player, selected_player, nominal_ticks, sounds)?;
        }
        Ok(())
    }

    /// Settle draw/sheath state in the admitted pre-traversal model pass.
    /// Thresholds are installed `attr_draw_frame`/`attr_sheath_frame` and compare the wrapping animation
    /// progress byte, independently of model frames and command cursors. This logical
    /// stage does not provide weapon attachment geometry or hit positions.
    /// Follows preservation's [equipped-weapon transition](https://github.com/michidk/redguard-preservation/commit/4221864).
    pub fn update_actor_weapon_transition(
        &mut self,
        id: ScriptActorId,
        inputs: WeaponInputs,
        hud: &crate::script::ScriptHud,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let world = self.world;
        self.combat_receiver(id, inputs.selected_player)?
            .update_weapon_transition(inputs, hud, nominal_ticks, sounds)
            .with_context(|| {
                format!(
                    "world {world} instance {} equipped-weapon transition",
                    id.index
                )
            })
    }

    /// Clear an admitted receiver's weapon and motion state. Selected draw/sheath
    /// playback restores its stored default, with immediate commands at nominal ticks.
    pub fn cleanup_actor_weapon(
        &mut self,
        id: ScriptActorId,
        selected_player: ScriptActorId,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let world = self.world;
        self.combat_receiver(id, selected_player)?
            .cleanup(selected_player, nominal_ticks, sounds)
            .with_context(|| format!("world {world} instance {} weapon cleanup", id.index))
    }

    /// Apply draw admission without setting the drawn flag or requesting a group.
    /// The caller supplies established item-system and shell state.
    pub fn admit_actor_weapon_draw(
        &mut self,
        id: ScriptActorId,
        inputs: WeaponInputs,
        nominal_ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let world = self.world;
        self.combat_receiver(id, inputs.selected_player)?
            .draw(inputs, nominal_ticks, sounds)
            .with_context(|| format!("world {world} instance {} weapon draw admission", id.index))
    }

    /// Enter lifecycle six with synchronous weapon setup and type-zero taunt
    /// presentation. No portable numeric result is established for this effect.
    #[cfg(feature = "test-support")]
    pub fn begin_actor_combat(
        &mut self,
        id: ScriptActorId,
        inputs: CombatEntryInputs,
        random: &mut cyrus_game::random::EngineRandom,
        playback: &mut dyn crate::script::CombatTauntPlayback,
        sounds: &mut dyn FnMut(ScriptActorId, crate::script::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        self.resolve(id)?;
        self.resolve(inputs.weapon.selected_player)?;
        let source = PreparedTaunt(std::cell::RefCell::new(playback));
        let result = self
            .combat_receiver(id, inputs.weapon.selected_player)?
            .begin(inputs, Some(random), Some(&source), sounds);
        result.map_err(|error| {
            let message = format!(
                "world {} instance {} combat entry: {error:#}",
                self.world, id.index
            );
            self.actors[id.index].update_failure = Some(message.clone());
            anyhow::anyhow!(message)
        })
    }
}

#[cfg(feature = "test-support")]
struct PreparedTaunt<'a>(std::cell::RefCell<&'a mut dyn crate::script::CombatTauntPlayback>);
#[cfg(feature = "test-support")]
impl std::fmt::Debug for PreparedTaunt<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PreparedTaunt")
    }
}
#[cfg(feature = "test-support")]
impl crate::script::CombatTauntSource for PreparedTaunt<'_> {
    fn with_playback(
        &self,
        update: &mut dyn FnMut(&mut dyn crate::script::CombatTauntPlayback) -> Result<()>,
    ) -> Result<()> {
        let mut playback = self
            .0
            .try_borrow_mut()
            .context("combat taunt playback already borrowed")?;
        update(&mut **playback)
    }
}

#[cfg(test)]
mod tests;
