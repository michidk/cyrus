//! Torches: `LightTorch` and `UnlightTorch`, the burn countdown and the held-torch progression.
//!
//! A torch burns while the actor's counter is nonzero. Lighting and dousing are lifecycle states
//! 33 and 34 that play `anim_light_torch` and `anim_unlight_torch`; the counter changes once the group reaches
//! the actor's lighting or dousing frame threshold. Presentation of the held torch and its light
//! belongs to the model attachment owner; it publishes the transient light for rendering.
use super::{GameHost, ScriptActorId, ScriptWorld};
use crate::script::JumpMotion;
use crate::script::LivingState;
use anyhow::{Context, Result};
use cyrus_assets::surface::Surface;
use cyrus_soup::Native;
use cyrus_soup::{AnimationGroup, Attribute};

/// Goldfinger refresh value, following preservation `engine/cheats.md`.
const RETAINED_TORCH_BURN_TICKS: u8 = 100;

impl ScriptWorld {
    fn torch_gates(
        &self,
        id: ScriptActorId,
        inputs: &TorchInputs,
        group: AnimationGroup,
    ) -> Result<bool> {
        let actor = &self.actors[self.resolve(id)?];
        let Some(control) = actor.control.as_ref() else {
            return Ok(false);
        };
        let has_group = actor
            .animation
            .as_ref()
            .is_some_and(|animation| animation.playback.has_group(group));
        Ok(inputs.item_system_ready
            && !inputs.shell
            && has_group
            && !control.living_state.is_bounce())
    }

    /// `LightTorch`: begin lighting when nothing else holds the actor. An actor that cannot light
    /// stays unchanged.
    pub(super) fn light_torch(
        &mut self,
        id: ScriptActorId,
        inputs: TorchInputs,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        if !self.torch_gates(id, &inputs, AnimationGroup::LIGHT_TORCH)? {
            return Ok(());
        }
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        let control = actor.control.as_ref().expect("gated control");
        let animating = lighting_or_dousing(actor);
        let refused = actor.surface.is_some_and(Surface::is_water)
            || control.torch_burning != 0
            || animating
            || inputs.drawing
            || inputs.sheathing
            || inputs.holding
            || control.falling_state != JumpMotion::NONE
            || control.queued_motion != JumpMotion::NONE
            || control.living_state == LivingState::HANGING
            || control.living_state.is_ledge();
        if refused {
            return Ok(());
        }
        self.request_ordinary_group(id, AnimationGroup::LIGHT_TORCH, false, ticks, sounds)?;
        let control = self.actors[index].control.as_mut().expect("gated control");
        control.living_state = LivingState::LIGHTING_TORCH;
        control.extra_time = 0;
        Ok(())
    }

    /// `UnlightTorch`: begin dousing unless the actor is mid-transition or busy with a weapon.
    pub(super) fn unlight_torch(
        &mut self,
        id: ScriptActorId,
        inputs: TorchInputs,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        if !self.torch_gates(id, &inputs, AnimationGroup::UNLIGHT_TORCH)? {
            return Ok(());
        }
        let index = self.resolve(id)?;
        if lighting_or_dousing(&self.actors[index]) || inputs.drawing || inputs.sheathing {
            return Ok(());
        }
        self.request_ordinary_group(id, AnimationGroup::UNLIGHT_TORCH, false, ticks, sounds)?;
        let control = self.actors[index].control.as_mut().expect("gated control");
        control.living_state = LivingState::DOUSING_TORCH;
        control.extra_time = 0;
        Ok(())
    }

    /// The burn countdown, once every eight world-loop iterations for an actor with a burning
    /// torch that is not being doused. In deep water the torch goes out at once; in shallow water
    /// it is doused; otherwise the counter loses the nominal ticks and dousing starts at zero.
    pub(super) fn update_torch_burn(
        &mut self,
        id: ScriptActorId,
        inputs: TorchInputs,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        let Some(control) = actor.control.as_ref() else {
            return Ok(());
        };
        if control.torch_burning == 0
            || self.globals.world_loop_frame & 7 != 0
            || control.living_state == LivingState::DOUSING_TORCH
        {
            return Ok(());
        }
        // With goldfinger on, the selected player's counter becomes a full 100 here and the water
        // branches and the countdown do not run that update (preservation `engine/cheats.md`).
        if inputs.retained && self.selected_player() == Some(id) {
            self.actors[index]
                .control
                .as_mut()
                .expect("checked control")
                .torch_burning = RETAINED_TORCH_BURN_TICKS;
            return Ok(());
        }
        let surface = actor.surface.unwrap_or_default();
        let control = self.actors[index]
            .control
            .as_mut()
            .expect("checked control");
        if surface.is_deep_water() {
            control.torch_burning = 0;
        } else if surface.is_water() {
            self.unlight_torch(id, inputs, ticks, sounds)?;
        } else {
            control.torch_burning = control.torch_burning.saturating_sub(ticks.min(255) as u8);
            if control.torch_burning == 0 {
                self.unlight_torch(id, inputs, ticks, sounds)?;
            }
        }
        Ok(())
    }

    /// The held-torch progression for an actor whose held-item byte is set: lighting finishes at
    /// the lighting frame threshold and starts the burn from the saved counter, or from the
    /// installed start value when none is saved; dousing finishes at its threshold, saving the
    /// counter, and spends the torch when it had burned out. Deep water or a held weapon drops
    /// the held item.
    pub(super) fn update_held_torch(
        &mut self,
        id: ScriptActorId,
        inputs: TorchInputs,
        ticks: u32,
        torch_start: &mut dyn FnMut() -> Result<u8>,
        spend: &mut dyn FnMut(u8) -> Result<()>,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        let Some(control) = actor.control.as_ref() else {
            return Ok(());
        };
        let Some(item) = control.held_item.filter(|&item| item != 0) else {
            return Ok(());
        };
        if !inputs.item_system_ready || actor.animation.is_none() || inputs.shell {
            return Ok(());
        }
        if actor.surface.is_some_and(Surface::is_deep_water) || inputs.holding {
            self.actors[index]
                .control
                .as_mut()
                .expect("checked control")
                .held_item = None;
            return Ok(());
        }
        let state = control.living_state;
        let (group, threshold) = match state {
            LivingState::LIGHTING_TORCH => (AnimationGroup::LIGHT_TORCH, Attribute::LightFrame),
            LivingState::DOUSING_TORCH => (AnimationGroup::UNLIGHT_TORCH, Attribute::UnlightFrame),
            _ => return Ok(()),
        };
        self.request_ordinary_group(id, group, false, ticks, sounds)?;
        let actor = &mut self.actors[index];
        let (current, _, progress) = actor
            .animation
            .as_ref()
            .context("held torch animation unavailable")?
            .playback
            .frame_wait_state()?;
        if current != i32::from(group) || actor.attributes[threshold] > progress {
            return Ok(());
        }
        let control = actor.control.as_mut().expect("checked control");
        if state == LivingState::LIGHTING_TORCH {
            if control.torch_saved == 0 {
                control.torch_saved = torch_start()?;
            }
            control.torch_burning = control.torch_saved;
            control.living_state = LivingState::ORDINARY;
        } else {
            let burned_out = control.torch_burning == 0;
            control.torch_saved = control.torch_burning;
            control.torch_burning = 0;
            control.living_state = LivingState::ORDINARY;
            control.held_item = None;
            if burned_out {
                spend(item)?;
            }
        }
        Ok(())
    }
}

/// Weapon and item-system facts the torch rules read from the caller.
#[derive(Clone, Copy)]
pub(super) struct TorchInputs {
    pub item_system_ready: bool,
    pub shell: bool,
    pub drawing: bool,
    pub sheathing: bool,
    pub holding: bool,
    /// The goldfinger cheat: the selected player's burning torch is held at a full counter.
    pub retained: bool,
}

/// Whether the actor is in, or playing the group of, a lighting or dousing transition.
fn lighting_or_dousing(actor: &super::ScriptActor) -> bool {
    let state = actor
        .control
        .as_ref()
        .map_or(LivingState::ORDINARY, |control| control.living_state);
    let group = actor.bound_animation_group().flatten();
    matches!(
        state,
        LivingState::LIGHTING_TORCH | LivingState::DOUSING_TORCH
    ) || matches!(
        group,
        Some(AnimationGroup::LIGHT_TORCH | AnimationGroup::UNLIGHT_TORCH)
    )
}

impl ScriptWorld {
    /// Torch rule inputs for an ordinary update of `index`.
    pub(super) fn ordinary_torch_inputs(
        &self,
        index: usize,
        inputs: super::ScriptInputs<'_>,
    ) -> Result<TorchInputs> {
        let item_system_ready = inputs
            .hud
            .map(super::super::ScriptHud::inventory_ready)
            .transpose()?
            .unwrap_or(false);
        let shell = inputs.shell_execution.unwrap_or(false);
        let actor = &self.actors[index];
        let (holding, drawing, sheathing) = match actor.control.as_ref() {
            Some(control) => super::super::activation::weapon_predicates(
                control.living_state,
                actor
                    .animation
                    .as_ref()
                    .map(|animation| super::super::ActivationAnimation {
                        group: animation.playback.current_group(),
                    }),
                control.combat.is_some(),
                control.weapon_drawn,
                actor.attributes[Attribute::HoldingWeapon],
                item_system_ready,
                shell,
            ),
            None => (false, false, false),
        };
        Ok(TorchInputs {
            item_system_ready,
            shell,
            drawing,
            sheathing,
            holding,
            retained: inputs.switches.torch_retained.unwrap_or(false),
        })
    }

    /// The burn countdown for one actor, as the ordinary update runs it ahead of the actor's own
    /// update.
    pub fn advance_torch_burn(
        &mut self,
        id: ScriptActorId,
        inputs: super::ScriptInputs<'_>,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let torch = self.ordinary_torch_inputs(index, inputs)?;
        self.update_torch_burn(id, torch, ticks, sounds)
    }

    /// Run the held-torch progression for one actor, recording a failure on the actor.
    pub fn run_held_torch(
        &mut self,
        id: ScriptActorId,
        inputs: super::ScriptInputs<'_>,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) {
        let Ok(index) = self.resolve(id) else {
            return;
        };
        let Some(item) = self.actors[index]
            .control
            .as_ref()
            .and_then(|control| control.held_item)
            .filter(|&item| item != 0)
        else {
            return;
        };
        let result = (|| -> Result<()> {
            let torch = self.ordinary_torch_inputs(index, inputs)?;
            let hud = inputs
                .hud
                .context("held torch inventory host unavailable")?;
            anyhow::ensure!(
                !torch.item_system_ready || hud.item_defined(u16::from(item)),
                "held item {item}: ITEM.INI definition absent"
            );
            self.update_held_torch(
                id,
                torch,
                ticks,
                &mut || hud.torch_start(),
                &mut |item| hud.drop_one(u16::from(item)),
                sounds,
            )
        })();
        if let Err(error) = result {
            let actor = &mut self.actors[index];
            actor.update_failure = Some(format!(
                "world {} instance {} actor {} held torch: {error:#}",
                self.world,
                index,
                actor.name()
            ));
        }
    }
}

impl GameHost<'_, '_, '_, '_> {
    /// Read-only torch predicates follow the ordinary gates, then action before animation.
    pub(super) fn receiver_torch_predicate(&self, function: Native) -> Result<bool> {
        let actor = &self.registry.actors[self.index];
        if !self
            .inputs
            .hud
            .context("torch inventory host unavailable")?
            .inventory_ready()?
        {
            return Ok(false);
        }
        let Some(control) = actor.control.as_ref() else {
            return Ok(false);
        };
        if actor.animation.is_none() {
            return Ok(false);
        }
        if self
            .inputs
            .shell_execution
            .context("torch shell context unavailable")?
        {
            return Ok(false);
        }
        let lighting = || {
            control.living_state == LivingState::LIGHTING_TORCH
                || actor.bound_animation_group().flatten() == Some(AnimationGroup::LIGHT_TORCH)
        };
        let unlighting = || {
            control.living_state == LivingState::DOUSING_TORCH
                || actor.bound_animation_group().flatten() == Some(AnimationGroup::UNLIGHT_TORCH)
        };
        Ok(match function {
            Native::IsLightingTorch => lighting(),
            Native::IsUnlightingTorch => unlighting(),
            Native::IsLightingOrUnlighting => lighting() || unlighting(),
            _ => unreachable!("torch predicate dispatcher"),
        })
    }
    pub(super) fn torch_inputs(&self, index: usize, function: Native) -> Result<TorchInputs> {
        let (holding, drawing, sheathing) = self.actor_weapon_predicates(index, function)?;
        Ok(TorchInputs {
            item_system_ready: self
                .inputs
                .hud
                .context("torch inventory host unavailable")?
                .inventory_ready()?,
            shell: self
                .inputs
                .shell_execution
                .context("torch shell context unavailable")?,
            drawing,
            sheathing,
            holding,
            retained: self.inputs.switches.torch_retained.unwrap_or(false),
        })
    }
}
